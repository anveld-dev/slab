//! Rerun 0.47.0's own Rust crates, timed directly, and what `bench` needs to know about files that aren't ours.
//!
//!     rerun-native time FILE.rrd PATH COMPONENT      opening, one field, everything
//!     rerun-native table FILE.rrd QUESTIONS...       many fields lined up by time, with Rerun's dataframe engine
//!     rerun-native loaded FILE.rrd QUESTIONS...      the same tables, with the whole recording already in memory
//!     rerun-native ask FILE.rrd QUESTIONS            one field at a moment: from the file, from memory, then from the
//!                                                    viewer's cache, twice
//!     rerun-native cold FILE.rrd                     everything, once: evict the file from the OS's memory first
//!     rerun-native clips FILE.rrd QUESTIONS          video for a moment; FILE.rrd must come from `rerun rrd optimize`
//!     rerun-native shots FILE.rrd QUESTIONS          the same, only from memory, and asked twice
//!     rerun-native first FILE.rrd QUESTIONS LINE    opening the file, then its first video jump, in microseconds
//!     rerun-native encode FILE.rrd GOES              packing everything in it again, from memory to memory
//!     rerun-native threads FILE.rrd N QUESTIONS...   everything, then tables, split over N threads
//!     rerun-native record LOG.bin OUT.rrd HOW REPEATS SPEED      logging, see `record.rs`
//!     rerun-native serve DIR PORT WAIT_MS MB_PER_SECOND          a slow file server, see `server.rs`
//!     rerun-native far URL PATH COMPONENT MOMENTS TABLES...      the same questions from there, see `far.rs`
//!     rerun-native farclips URL QUESTIONS
//!     rerun-native others ...                        the same questions for MCAP, see `others.rs`
//!
//! It uses one thread, mimalloc and a release build, as Rerun does. Every line is tab-separated, in milliseconds
//! (`ask` and `clips` in microseconds). One field and tables use the quicker of two ways: loading only the chunks
//! needed, or reading the whole file and picking from that. "Kept" means everything is in memory at the end.
//! Otherwise each chunk is let go before the next one is read.
use futures::executor::block_on;
use re_chunk::{ArrowArray as _, Chunk, ChunkId, LatestAtQuery, RangeQuery};
use re_chunk_index::{ChunkProvider as _, RrdManifest};
use re_chunk_store::{ChunkStore, ChunkStoreConfig, ChunkStoreHandle, ChunkTrackingMode};
use re_query::QueryCache;
use re_dataframe::{QueryEngine, QueryExpression, SparseFillStrategy, TimelineName, ViewContentsSelector};
use re_log_encoding::{Decoder, Encoder, RrdChunkProvider, read_rrd_footer};
use re_log_msg::LogMsg;
use re_log_types::{AbsoluteTimeRange, EntityPath, StoreId, TimeInt};
mod ask_answers;
mod ask_data;
mod ask_demos;
mod ask_shapes;
mod ask_trips;
mod far;
mod others;
mod others_damage;
mod others_mcap;
mod record;
mod server;
use std::{collections::BTreeSet, fs::File, io::BufReader, sync::Arc, time::Instant};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

type Source = RrdChunkProvider<File>;

fn mid<T>(mut f: impl FnMut() -> T) -> (f64, T) {
    let mut ts = vec![];
    let mut last = None;
    while ts.len() < 7 && ts.iter().sum::<f64>() < 1000.0 {      // slow ones get fewer goes
        drop(last.take());
        let t = Instant::now();
        let r = f();
        ts.push(t.elapsed().as_secs_f64() * 1e3);
        last = Some(r);
    }
    ts.sort_by(f64::total_cmp);
    (ts[(ts.len() - 1) / 2], last.unwrap())
}

/// Every recording and layout in the file, ready to load chunks from. Like `RrdReader(path).store()`.
fn open(path: &str) -> Vec<(StoreId, Source)> {
    let footer = block_on(read_rrd_footer(&File::open(path).unwrap())).unwrap().expect("no index");
    footer.manifests.into_iter().map(|(id, raw)| (id, Source::from_reader(File::open(path).unwrap(), path, Arc::new(raw)).unwrap())).collect()
}

fn holding(m: &RrdManifest, path: &EntityPath, comp: &str) -> Vec<ChunkId> {
    let mut ids: Vec<ChunkId> = vec![];
    if let Some(x) = m.static_map().get(path) { ids.extend(x.iter().filter(|(c, _)| c.as_str() == comp).map(|(_, id)| *id)); }
    if let Some(x) = m.temporal_map().get(path) { for per in x.values() { for (c, all) in per { if c.as_str() == comp { ids.extend(all.keys()); } } } }
    ids.sort(); ids.dedup();
    ids
}

fn field(path: &str, ent: &EntityPath, comp: &str) -> usize {
    let mut rows = 0;
    for (id, s) in open(path) {
        if !id.is_recording() { continue; }
        for c in block_on(s.load_chunks(&holding(s.manifest(), ent, comp))).unwrap() {
            let col = c.components().values().find(|x| x.descriptor.component.as_str() == comp).unwrap();
            rows += std::hint::black_box(&col.list_array).len();
        }
    }
    rows
}

fn by_index(path: &str) -> Vec<Arc<Chunk>> {
    open(path).iter().flat_map(|(_, s)| block_on(s.load_chunks(s.manifest().col_chunk_ids())).unwrap()).collect()
}

fn front_to_back(path: &str, keep: bool) -> (usize, Vec<Chunk>) {
    let (mut n, mut out) = (0, vec![]);
    for m in Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).unwrap())) {
        if let LogMsg::ArrowMsg(_, a) = m.unwrap() { let c = Chunk::from_arrow_msg(&a).unwrap(); n += 1; if keep { out.push(c) } else { std::hint::black_box(&c); } }
    }
    (n, out)
}

/// Prints the bytes that come out, and the milliseconds of each go.
fn encode(path: &str, goes: usize) {
    let all: Vec<LogMsg> = Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).unwrap())).map(|m| m.unwrap()).collect();
    // Chunks are what its logging library has in memory when it starts to write.
    let chunks: Vec<Option<Chunk>> = all.iter().map(|m| if let LogMsg::ArrowMsg(_, a) = m { Some(Chunk::from_arrow_msg(a).unwrap()) } else { None }).collect();
    let (mut took, mut size) = (String::new(), 0);
    let room = std::fs::metadata(path).unwrap().len() as usize * 9 / 8;
    for _ in 0..goes {
        let t = Instant::now();
        let mut e = Encoder::new_eager(re_build_info::CrateVersion::LOCAL, re_log_encoding::EncodingOptions::PROTOBUF_COMPRESSED, Vec::with_capacity(room)).unwrap();
        for (m, c) in all.iter().zip(&chunks) {
            match (m, c) { (LogMsg::ArrowMsg(id, _), Some(c)) => e.append(&LogMsg::ArrowMsg(id.clone(), c.to_arrow_msg().unwrap())), _ => e.append(m) }.unwrap();
        }
        e.finish().unwrap();
        size = std::hint::black_box(e.into_inner().unwrap()).len();
        took += &format!("\t{:.3}", t.elapsed().as_secs_f64() * 1e3);
    }
    println!("{size}{took}");
}

/// The same, but letting go of each chunk before loading the next, so memory gets reused.
fn one_by_one(path: &str) -> usize {
    let mut n = 0;
    for (_, s) in open(path) { for id in s.manifest().col_chunk_ids() { n += std::hint::black_box(block_on(s.load_chunks(&[*id])).unwrap()).len(); } }
    n
}

const FRAME: &str = "VideoStream:sample";
const MARK: &str = "VideoStream:is_keyframe";

struct Question { path: EntityPath, clock: String, at: i64 }

/// The latest mark at or before `at`, then every frame from there on. Reads only what the index says it must.
fn clip(m: &RrdManifest, q: &Question, load: &dyn Fn(&[ChunkId]) -> Vec<Arc<Chunk>>) -> usize {
    let Some(per) = m.temporal_map().get(&q.path).and_then(|x| x.iter().find(|(t, _)| t.name().as_str() == q.clock)) else { return 0 };
    let (clock, per) = (*per.0.name(), per.1);
    let get = |name: &str| per.iter().find(|(c, _)| c.as_str() == name);
    let (Some((mark, marks)), Some((frame, frames))) = (get(MARK), get(FRAME)) else { return 0 };
    let at = TimeInt::saturated_temporal(q.at);
    // The end is the last frame at or before `at`, but asking for `at` gives the same frames.
    let mut order: Vec<_> = marks.iter().filter(|(_, e)| e.time_range.min() <= at).collect();
    order.sort_by_key(|(_, e)| std::cmp::Reverse(e.time_range.max().min(at)));
    let ask = LatestAtQuery::new(clock, at);
    let mut best: Option<TimeInt> = None;
    for (id, e) in order {
        if best.is_some_and(|b| e.time_range.max().min(at) < b) { break; }
        for c in load(&[*id]) { if let Some((t, _)) = c.latest_at(&ask, *mark).and_then(|u| u.index(Some(&clock))) { best = best.max(Some(t)); } }
    }
    let Some(from) = best else { return 0 };
    let span = AbsoluteTimeRange::new(from, at);
    let ids: Vec<ChunkId> = frames.iter().filter(|(_, e)| e.time_range.intersects(span)).map(|(id, _)| *id).collect();
    let ask = RangeQuery::new(clock, span);
    let mut n = 0;
    for c in load(&ids) { let r = c.range(&ask, *frame); n += std::hint::black_box(&r).num_rows(); }
    n
}

/// Loads the chunks a table needs, or all of them, into the store Rerun's engine asks.
fn store(s: &Source, only: Option<&[EntityPath]>) -> ChunkStoreHandle { store_of(s.manifest(), &|ids| block_on(s.load_chunks(ids)).unwrap(), only) }

fn store_of(m: &RrdManifest, load: &dyn Fn(&[ChunkId]) -> Vec<Arc<Chunk>>, only: Option<&[EntityPath]>) -> ChunkStoreHandle {
    let mut ids: Vec<ChunkId> = vec![];
    match only {
        None => ids.extend(m.col_chunk_ids()),
        Some(paths) => for p in paths {
            if let Some(x) = m.static_map().get(p) { ids.extend(x.values()); }
            if let Some(x) = m.temporal_map().get(p) { for per in x.values() { for all in per.values() { ids.extend(all.keys()); } } }
        },
    }
    ids.sort(); ids.dedup();
    let mut store = ChunkStore::new(m.store_id().clone(), ChunkStoreConfig::COMPACTION_DISABLED);
    for c in load(&ids) { store.insert_chunk(&c).unwrap(); }
    ChunkStoreHandle::new(store)
}

fn ask(store: &ChunkStoreHandle, q: &QueryExpression) -> usize {
    QueryEngine::from_store(store.clone()).query(q.clone()).into_batch_iter().map(|b| std::hint::black_box(b).num_rows()).sum()
}

fn recording(path: &str) -> Source { open(path).into_iter().find(|(id, _)| id.is_recording()).unwrap().1 }

/// The other way in: read the whole file, then ask. It's quicker when a path has thousands of tiny chunks.
fn store_all(path: &str) -> ChunkStoreHandle {
    let all = front_to_back(path, true).1;
    let (id, _) = open(path).into_iter().find(|(id, _)| id.is_recording()).unwrap();
    let mut store = ChunkStore::new(id, ChunkStoreConfig::COMPACTION_DISABLED);
    for c in all { store.insert_chunk(&Arc::new(c)).unwrap(); }
    ChunkStoreHandle::new(store)
}

/// The paths a question needs, and the question as Rerun puts it.
fn question(f: &str) -> (Vec<EntityPath>, QueryExpression) {
    let text = std::fs::read_to_string(f).unwrap();
    let l: Vec<&str> = text.lines().collect();
    let (head, when): (Vec<&str>, Vec<&str>) = (l[0].split('\t').collect(), l[1].split('\t').collect());
    let mut paths: Vec<EntityPath> = l[3..].iter().map(|x| EntityPath::parse_forgiving(x.split('\t').next().unwrap())).collect();
    paths.dedup();
    let q = QueryExpression {
        view_contents: Some(ViewContentsSelector(paths.iter().map(|p| (p.clone(), None)).collect())),
        filtered_index: Some(TimelineName::try_new(head[2]).unwrap()),
        using_index_values: (when[0] == "at").then(|| when[1..].iter().map(|t| TimeInt::new_temporal(t.parse::<i64>().unwrap())).collect::<BTreeSet<_>>()),
        sparse_fill_strategy: if head[3] == "fill" { SparseFillStrategy::LatestAtGlobal } else { SparseFillStrategy::None },
        ..Default::default()
    };
    (paths, q)
}

fn table(path: &str, questions: &[String]) {
    for f in questions {
        let (paths, q) = question(f);
        let (some, n) = mid(|| ask(&store(&recording(path), Some(&paths)), &q));
        let (all, m) = mid(|| ask(&store_all(path), &q));
        assert_eq!(n, m);
        println!("{:.3}\t{n}", some.min(all));
    }
}

/// The last value of a field at or before a moment, reading only the chunks the index says could have it.
fn moment(s: &Source, path: &EntityPath, comp: &str, clock: &str, at: i64) -> bool { moment_in(s.manifest(), &|ids| block_on(s.load_chunks(ids)).unwrap(), path, comp, clock, at) }

fn moment_in(m: &RrdManifest, load: &dyn Fn(&[ChunkId]) -> Vec<Arc<Chunk>>, path: &EntityPath, comp: &str, clock: &str, at: i64) -> bool {
    let load = |id: &ChunkId| load(&[*id]).remove(0);
    let at = TimeInt::saturated_temporal(at);
    if let Some((name, id)) = m.static_map().get(path).and_then(|x| x.iter().find(|(c, _)| c.as_str() == comp)) {
        return std::hint::black_box(load(id).latest_at(&LatestAtQuery::new(TimelineName::try_new(clock).unwrap(), at), *name)).is_some();
    }
    let Some((t, per)) = m.temporal_map().get(path).and_then(|x| x.iter().find(|(t, _)| t.name().as_str() == clock)) else { return false };
    let Some((name, chunks)) = per.iter().find(|(c, _)| c.as_str() == comp) else { return false };
    let mut order: Vec<_> = chunks.iter().filter(|(_, e)| e.time_range.min() <= at).collect();
    order.sort_by_key(|(_, e)| std::cmp::Reverse(e.time_range.max().min(at)));
    let ask = LatestAtQuery::new(*t.name(), at);
    let mut best = None;
    for (id, e) in order {
        if best.as_ref().is_some_and(|(b, _)| e.time_range.max().min(at) < *b) { break; }
        if let Some(u) = load(id).latest_at(&ask, *name) { let x = u.index(Some(t.name())); if x > best.as_ref().map(|(b, r)| (*b, *r)) { best = x; } std::hint::black_box(&u); }
    }
    best.is_some()
}

/// Half under, 99% under, the worst, and how many had an answer.
fn spread(mut v: Vec<f64>, n: usize) {
    v.sort_by(f64::total_cmp);
    println!("{:.2}\t{:.2}\t{:.2}\t{n}", v[v.len() / 2], v[v.len() * 99 / 100], v[v.len() - 1]);
}

/// Four lines: reading from the file, asking the loaded store, asking the viewer's cache, and asking that again.
fn moments(path: &str, questions: &str) {
    let s = recording(path);
    let text = std::fs::read_to_string(questions).unwrap();
    let qs: Vec<(EntityPath, re_chunk::ComponentIdentifier, TimelineName, i64)> = text.lines().map(|l| { let q: Vec<&str> = l.split('\t').collect(); (EntityPath::parse_forgiving(q[2]), (&*String::from(q[3]).leak()).into(), TimelineName::try_new(q[4]).unwrap(), q[5].parse().unwrap()) }).collect();
    let run = |f: &dyn Fn(&(EntityPath, re_chunk::ComponentIdentifier, TimelineName, i64)) -> bool| {
        let (mut v, mut n) = (vec![], 0);
        for q in &qs { let t = Instant::now(); n += f(q) as usize; v.push(t.elapsed().as_secs_f64() * 1e6); }
        spread(v, n);
    };
    run(&|(p, c, t, at)| moment(&s, p, c.as_str(), t.as_str(), *at));
    let whole = store(&s, None);
    run(&|(p, c, t, at)| {
        let ask = LatestAtQuery::new(*t, TimeInt::saturated_temporal(*at));
        let found = whole.read().latest_at_relevant_chunks(ChunkTrackingMode::Report, &ask, p, *c);
        let best = found.chunks.iter().filter_map(|x| x.latest_at(&ask, *c)).max_by_key(|u| u.index(Some(t)));
        std::hint::black_box(best).is_some()
    });
    let cache = QueryCache::new(whole);
    for _ in 0..2 { run(&|(p, c, t, at)| { let r = cache.latest_at(ChunkTrackingMode::Report, &LatestAtQuery::new(*t, TimeInt::saturated_temporal(*at)), p, [*c]); matches!(std::hint::black_box(&r).get(*c), re_query::ComponentState::Loaded(..)) }); }
}

/// Tables with the whole recording already in memory.
fn loaded(path: &str, questions: &[String]) {
    let whole = store(&recording(path), None);
    for f in questions { let q = question(f).1; let (t, n) = mid(|| ask(&whole, &q)); println!("{t:.3}\t{n}"); }
}

/// Everything, then each table, with the work shared by `n` threads. Whoever is free takes the next piece.
fn threads(path: &str, n: usize, questions: &[String]) {
    use std::sync::{Mutex, atomic::{AtomicUsize, Ordering::Relaxed}};
    let share = |pieces: usize, f: &(dyn Fn(usize) -> usize + Sync)| { let (next, sum) = (AtomicUsize::new(0), AtomicUsize::new(0)); std::thread::scope(|s| for _ in 0..n { s.spawn(|| loop { let i = next.fetch_add(1, Relaxed); if i >= pieces { break; } sum.fetch_add(f(i), Relaxed); }); }); sum.into_inner() };
    let load = |s: &Source, ids: &[ChunkId]| { let out = Mutex::new(vec![]); let size = ids.len().div_ceil(n * 4).max(1); share(ids.len().div_ceil(size), &|i| { let x = block_on(s.load_chunks(&ids[i * size..((i + 1) * size).min(ids.len())])).unwrap(); out.lock().unwrap().extend(x); 1 }); out.into_inner().unwrap() };
    let (one, a) = mid(|| open(path).iter().map(|(_, s)| { let ids = s.manifest().col_chunk_ids(); share(ids.len(), &|i| std::hint::black_box(block_on(s.load_chunks(&[ids[i]])).unwrap()).len()) }).sum::<usize>());
    let (many, b) = mid(|| open(path).iter().map(|(_, s)| { let ids = s.manifest().col_chunk_ids(); let size = ids.len().div_ceil(n * 4).max(1); share(ids.len().div_ceil(size), &|i| std::hint::black_box(block_on(s.load_chunks(&ids[i * size..((i + 1) * size).min(ids.len())])).unwrap()).len()) }).sum::<usize>());
    assert_eq!(a, b);
    let (kept, _) = mid(|| open(path).iter().map(|(_, s)| load(s, s.manifest().col_chunk_ids()).len()).sum::<usize>());
    // Front to back needs no index, which takes 100 ms to open in one flight log. It only uses one thread.
    let (front, _) = mid(|| front_to_back(path, false).0);
    let (front_kept, _) = mid(|| front_to_back(path, true).0);
    println!("everything\t{:.3}\t{a}\nkept\t{:.3}\t{a}", one.min(many).min(front), kept.min(front_kept));
    for f in questions {
        let (paths, q) = question(f);
        // Load on every thread, then answer on one, or give each thread its own stretch of time.
        let whole = || { let s = recording(path); store_of(s.manifest(), &|ids| load(&s, ids), Some(&paths)) };
        let (alone, rows) = mid(|| ask(&whole(), &q));
        let split_up = |st: ChunkStoreHandle| {
            let mut times: Vec<i64> = match &q.using_index_values {
                Some(v) => v.iter().map(|t| t.as_i64()).collect(),
                None => { let clock = q.filtered_index.unwrap(); let st = st.read(); st.iter_physical_chunks().filter_map(|c| c.timelines().get(&clock).map(|t| (t.time_range().min().as_i64(), t.time_range().max().as_i64()))).flat_map(|(a, b)| (0..8).map(move |k| a + (b - a) / 8 * k)).collect() }
            };
            times.sort(); times.dedup();
            let k = (n * 4).min(times.len());
            let cut = |i: usize| if i == 0 { TimeInt::MIN } else if i == k { TimeInt::MAX } else { TimeInt::new_temporal(times[times.len() * i / k]) };
            share(k, &|i| {
                let mut one = q.clone();
                let (a, b) = (cut(i), if i + 1 == k { TimeInt::MAX } else { TimeInt::new_temporal(cut(i + 1).as_i64() - 1) });
                match &q.using_index_values { Some(v) => one.using_index_values = Some(v.iter().filter(|t| **t >= a && **t <= b).copied().collect()), None => one.filtered_index_range = Some(AbsoluteTimeRange::new(a, b)) }
                ask(&st, &one)
            })
        };
        let both = [mid(|| split_up(whole())), mid(|| split_up(store_all(path)))];
        let (split, m) = both.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        assert_eq!(rows, m, "splitting changed the table");
        println!("{:.3}\t{alone:.3}\t{split:.3}\t{rows}", alone.min(split));
    }
}

fn clip_questions(questions: &str) -> Vec<Question> {
    std::fs::read_to_string(questions).unwrap().lines().map(|l| { let q: Vec<&str> = l.split('\t').collect(); Question { path: EntityPath::parse_forgiving(q[2]), clock: q[3].into(), at: q[4].parse().unwrap() } }).collect()
}

/// A fresh program opens a recording and jumps into a video once: how long opening took, then the jump, in microseconds.
fn first(path: &str, questions: &str, k: usize) {
    let qs = clip_questions(questions);
    let t = Instant::now();
    let s = recording(path);
    let opened = t.elapsed();
    let t = Instant::now();
    let n = clip(s.manifest(), &qs[k % qs.len()], &|ids: &[ChunkId]| block_on(s.load_chunks(ids)).unwrap());
    println!("{:.1}\t{:.1}\t{n}", opened.as_secs_f64() * 1e6, t.elapsed().as_secs_f64() * 1e6);
}

/// `held`: only from memory, and nothing asked before the first go. Then the same again.
fn clips(path: &str, questions: &str, held: bool) {
    let s = recording(path);
    let qs = clip_questions(questions);
    let store = store(&s, None);
    let store = store.read();
    let run = |load: &dyn Fn(&[ChunkId]) -> Vec<Arc<Chunk>>| {
        let (mut v, mut n) = (vec![], 0);
        for q in &qs { let t = Instant::now(); n += clip(s.manifest(), q, load); v.push(t.elapsed().as_secs_f64() * 1e6); }
        spread(v, n);
    };
    if held { run(&|ids| ids.iter().map(|id| store.physical_chunk(id).unwrap().clone()).collect()); } else { run(&|ids| block_on(s.load_chunks(ids)).unwrap()); }
    run(&|ids| ids.iter().map(|id| store.physical_chunk(id).unwrap().clone()).collect());      // as in the viewer, with everything already loaded
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "time" => {
            let (path, ent, comp) = (&a[2], EntityPath::parse_forgiving(&a[3]), &a[4]);
            let (o, _) = mid(|| open(path));
            let (f, rows) = mid(|| field(path, &ent, comp));
            let (k1, n1) = mid(|| by_index(path).len());
            let (k2, n2) = mid(|| front_to_back(path, true).0);
            let (e1, n3) = mid(|| one_by_one(path));
            let (e2, n4) = mid(|| front_to_back(path, false).0);
            assert!(n1 == n2 && n2 == n3 && n3 == n4, "{n1} {n2} {n3} {n4}");
            println!("{o:.3}\t{:.3}\t{:.3}\t{:.3}\t{rows}", f.min(e2), e1.min(e2), k1.min(k2));
        }
        "table" => table(&a[2], &a[3..]),
        "loaded" => loaded(&a[2], &a[3..]),
        "cold" => { let t = Instant::now(); let n = front_to_back(&a[2], false).0; println!("{:.3}\t{n}", t.elapsed().as_secs_f64() * 1e3) }
        "ask" => moments(&a[2], &a[3]),
        "clips" => clips(&a[2], &a[3], false),
        "shots" => clips(&a[2], &a[3], true),
        "first" => first(&a[2], &a[3], a[4].parse().unwrap()),
        "encode" => encode(&a[2], a[3].parse().unwrap()),
        "threads" => threads(&a[2], a[3].parse().unwrap(), &a[4..]),
        "record" => record::record(&a[2], &a[3], &a[4], a[5].parse().unwrap(), a[6].parse().unwrap()),
        "serve" => server::serve(a[2].clone(), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap()),
        "far" => far::far(&a[2], &a[3], &a[4], &a[5], &a[6..]),
        "others" => others::main(&a[2..]),
        "farclips" => far::far_clips(&a[2], &a[3]),
        other => if !(ask_answers::main(&a[1..]) || ask_data::main(&a[1..]) || ask_demos::main(&a[1..]) || ask_shapes::main(&a[1..]) || ask_trips::main(&a[1..])) { panic!("don't know {other}") },
    }
}
