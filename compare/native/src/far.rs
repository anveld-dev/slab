//! Rerun's reader for files in cloud storage, `re_direct_fetch`, asking the slow server in `server.rs`. It opens the file by
//! fetching its first bytes and its last 1 MB. Then it merges nearby chunks into one request and sends up to 130 at
//! once, as `re_datafusion`'s chunk fetcher does.
use crate::*;
use futures::{StreamExt as _, stream};
use re_async::AsyncReadAt as _;
use re_direct_fetch::{DIRECT_FETCH_HTTP_CLIENT, HttpRangeReader, calculate_adaptive_concurrency, calculate_optimal_gap_size, decode_chunk_from_bytes, merge_ranges};
use re_log_encoding::MessageHeader;
use re_span::Span;

type Far = RrdChunkProvider<HttpRangeReader>;
struct Remote { reader: HttpRangeReader, stores: Vec<(StoreId, Far)>, count: String }

/// One for the whole program, because Rerun's connections are shared and stop working outside the runtime that made them.
static RT: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap());

impl Remote {
    fn open(url: &str) -> Self {
        let (reader, stores) = RT.block_on(async {
            let reader = HttpRangeReader::open(DIRECT_FETCH_HTTP_CLIENT.clone(), url.parse().unwrap()).await.unwrap();
            let footer = read_rrd_footer(&reader).await.unwrap().expect("no index");
            let stores = footer.manifests.into_iter().map(|(id, raw)| (id, Far::from_reader(reader.clone(), url, Arc::new(raw)).unwrap())).collect();
            (reader, stores)
        });
        let count = format!("{}/count", url.rsplit_once('/').unwrap().0);
        Self { reader, stores, count }
    }

    fn recording(&self) -> &Far { &self.stores.iter().find(|(id, _)| id.is_recording()).unwrap().1 }

    fn load(&self, m: &RrdManifest, ids: &[ChunkId]) -> Vec<Arc<Chunk>> {
        let (at, size) = (m.col_chunk_byte_offset(), m.col_chunk_byte_size());
        let (mut out, mut far) = (vec![], vec![]);
        for (i, id) in ids.iter().enumerate() {
            let row = m.chunk_row(*id).unwrap();
            // The index points past each chunk's header, but this decoder wants it too.
            let head = MessageHeader::ENCODED_SIZE_BYTES as u64;
            let span = Span::from_start_len(at[row] - head, size[row] + head);
            // Whatever came along when it was opened is free.
            match self.reader.cached(span) { Some(b) => out.push(Arc::new(decode_chunk_from_bytes(b).unwrap())), None => far.push((i, span)) }
        }
        let spans: Vec<Span<u64>> = far.iter().map(|x| x.1).collect();
        let parts = merge_ranges(far, calculate_optimal_gap_size(&spans, None));
        let fetches = parts.into_iter().map(|p| async move {
            let b = self.reader.read_exact_at(p.file_range).await.unwrap();
            p.chunks.iter().map(|c| Arc::new(decode_chunk_from_bytes(b.slice(c.span_in_merged.start as usize..c.span_in_merged.end() as usize)).unwrap())).collect::<Vec<_>>()
        });
        out.extend(RT.block_on(stream::iter(fetches).buffer_unordered(calculate_adaptive_concurrency(&spans)).collect::<Vec<_>>()).into_iter().flatten());
        out
    }

    /// Requests, rounds and bytes since the last time it was asked.
    fn counted(&self) -> String { RT.block_on(async { DIRECT_FETCH_HTTP_CLIENT.get(&self.count).send().await.unwrap().text().await.unwrap() }).trim().to_owned() }
}

/// Every line: what, middle milliseconds, requests, rounds, bytes (of the last go), and what came back.
fn say<T>(r: &Remote, what: &str, goes: usize, mut f: impl FnMut(usize) -> T, size: impl Fn(&T) -> usize) {
    let (mut v, mut n, mut all) = (vec![], 0, vec![]);
    r.counted();
    for i in 0..goes {
        let t = Instant::now();
        let x = f(i);
        v.push(t.elapsed().as_secs_f64() * 1e3);
        n += size(&x);
        all.push(r.counted().split('\t').map(|x| x.parse::<u64>().unwrap()).collect::<Vec<_>>());
    }
    v.sort_by(f64::total_cmp);
    let mean = |k: usize| all.iter().map(|x| x[k]).sum::<u64>() as f64 / goes as f64;
    println!("{what}\t{:.3}\t{:.1}\t{:.1}\t{:.0}\t{n}", v[goes / 2], mean(0), mean(1), mean(2));
}

pub fn far(url: &str, ent: &str, comp: &str, moments: &str, tables: &[String]) {
    let first = Remote::open(url);
    say(&first, "open", 3, |_| Remote::open(url), |_| 1);
    let r = Remote::open(url);
    let ent = EntityPath::parse_forgiving(ent);
    say(&r, "one field", 3, |_| r.stores.iter().filter(|(id, _)| id.is_recording()).map(|(_, s)| r.load(s.manifest(), &holding(s.manifest(), &ent, comp)).iter().map(|c| c.num_rows()).sum::<usize>()).sum::<usize>(), |x| *x);
    let text = std::fs::read_to_string(moments).unwrap();
    let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    let step = (lines.len() / 20).max(1);
    let m = r.recording().manifest();
    let load = |ids: &[ChunkId]| r.load(m, ids);
    say(&r, "one value", 20.min(lines.len()), |i| { let q = &lines[i * step]; moment_in(m, &load, &EntityPath::parse_forgiving(q[2]), q[3], q[4], q[5].parse().unwrap()) }, |x| *x as usize);
    for f in tables {
        let (paths, q) = question(f);
        say(&r, &format!("table {}", f.rsplit('/').next().unwrap()), 1, |_| ask(&store_of(m, &load, Some(&paths)), &q), |x| *x);
    }
    say(&r, "everything", 1, |_| r.stores.iter().map(|(_, s)| r.load(s.manifest(), s.manifest().col_chunk_ids()).len()).sum::<usize>(), |x| *x);
}

pub fn far_clips(url: &str, questions: &str) {
    let r = Remote::open(url);
    let m = r.recording().manifest();
    let qs = clip_questions(questions);
    let step = (qs.len() / 20).max(1);
    say(&r, "video jump", 20.min(qs.len()), |i| clip(m, &qs[i * step], &|ids| r.load(m, ids)), |x| *x);
}
