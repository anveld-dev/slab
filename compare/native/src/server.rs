//! A stand-in for cloud storage: files over HTTP, where every request waits before its first byte and all of them
//! share one connection's worth of speed.
//!
//! `GET /name` with a `Range` header, over HTTP/1.1. `GET /count` says how many requests, rounds and bytes there have
//! been since it was last asked, then starts again. A round is a request that couldn't have been sent earlier: it
//! arrived after an earlier one's whole answer had gone out.
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Count { requests: u64, bytes: u64, rounds: u64, done: u64 }

pub fn serve(dir: String, port: u16, wait_ms: u64, mb_per_second: f64) {
    let door = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let count = Arc::new(Mutex::new(Count::default()));
    let free = Arc::new(Mutex::new(Instant::now()));
    println!("ready on http://127.0.0.1:{}", door.local_addr().unwrap().port());
    for c in door.incoming() {
        let (c, dir, count, free) = (c.unwrap(), dir.clone(), count.clone(), free.clone());
        std::thread::spawn(move || { let _ = talk(c, &dir, wait_ms, mb_per_second, &count, &free); });
    }
}

fn talk(c: std::net::TcpStream, dir: &str, wait_ms: u64, speed: f64, count: &Mutex<Count>, free: &Mutex<Instant>) -> std::io::Result<()> {
    c.set_nodelay(true)?;
    let mut out = c.try_clone()?;
    let mut lines = BufReader::new(c);
    loop {
        let mut first = String::new();
        if lines.read_line(&mut first)? == 0 { return Ok(()); }
        let name = first.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_owned();
        let mut range = None;
        loop {
            let mut l = String::new();
            lines.read_line(&mut l)?;
            if l.trim().is_empty() { break; }
            if let Some(r) = l.to_ascii_lowercase().strip_prefix("range: bytes=") { let (a, b) = r.trim().split_once('-').unwrap(); range = Some((a.parse::<u64>().ok(), b.parse::<u64>().ok())); }
        }
        if name == "count" {
            let n = std::mem::take(&mut *count.lock().unwrap());
            let text = format!("{}\t{}\t{}\n", n.requests, n.rounds, n.bytes);
            write!(out, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}", text.len())?;
            continue;
        }
        let round = { let mut n = count.lock().unwrap(); n.requests += 1; let r = n.done + 1; n.rounds = n.rounds.max(r); r };
        std::thread::sleep(Duration::from_millis(wait_ms));
        // Only names in the folder, never a path out of it.
        let file = if name.contains("..") || name.contains('/') { Err(std::io::ErrorKind::NotFound.into()) } else { std::fs::File::open(format!("{dir}/{name}")) };
        let Ok(mut file) = file else { write!(out, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?; continue };
        let size = file.metadata()?.len();
        // `a-b`, `a-` to the end, or `-n` for the last n bytes.
        let (a, b) = match range { None => (0, size), Some((Some(a), b)) => (a, b.map_or(size, |b| (b + 1).min(size))), Some((None, n)) => (size.saturating_sub(n.unwrap_or(0)), size) };
        if a >= b { write!(out, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\n\r\n")?; continue; }
        write!(out, "HTTP/1.1 {}\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{}/{size}\r\nETag: \"{size}\"\r\nAccept-Ranges: bytes\r\n\r\n", if range.is_some() { "206 Partial Content" } else { "200 OK" }, b - a, b - 1)?;
        file.seek(SeekFrom::Start(a))?;
        let mut left = b - a;
        let mut some = vec![0u8; 65536];
        while left > 0 {
            let n = left.min(some.len() as u64) as usize;
            file.read_exact(&mut some[..n])?;
            // Everyone takes turns on the one line.
            let until = { let mut f = free.lock().unwrap(); *f = (*f).max(Instant::now()) + Duration::from_secs_f64(n as f64 / speed / 1e6); *f };
            if let Some(d) = until.checked_duration_since(Instant::now()) { if d > Duration::from_micros(200) { std::thread::sleep(d); } }
            out.write_all(&some[..n])?;
            left -= n as u64;
        }
        let mut n = count.lock().unwrap();
        n.bytes += b - a;
        n.done = n.done.max(round);
    }
}
