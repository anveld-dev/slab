//! One wrong byte in an MCAP: what the official library says when it reads the file back.

/// Runs something that may crash, in a copy of this program. Gives its answer, or `None` if it gave up.
fn apart(f: impl FnOnce() -> u8) -> Option<u8> {
    unsafe {
        let pid = libc::fork();
        if pid == 0 {
            libc::alarm(20);
            // A crash here is just an answer: no need for the OS to write a report about it.
            extern "C" fn gone(_: i32) { unsafe { libc::_exit(0) } }
            for s in [libc::SIGABRT, libc::SIGSEGV, libc::SIGBUS] { libc::signal(s, gone as *const () as usize); }
            let quiet = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY); libc::dup2(quiet, 2);
            let most = libc::rlimit { rlim_cur: 16 << 30, rlim_max: 16 << 30 }; libc::setrlimit(libc::RLIMIT_AS, &most);
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 }; libc::setrlimit(libc::RLIMIT_CORE, &none);
            libc::_exit(f() as i32);
        }
        let mut s = 0;
        libc::waitpid(pid, &mut s, 0);
        (libc::WIFEXITED(s)).then(|| libc::WEXITSTATUS(s) as u8)
    }
}

struct Chance(u64);
impl Chance { fn next(&mut self, n: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 % n } }

type Message = (u16, u64, Vec<u8>);
const WAYS: [&str; 3] = ["front to back", "front to back, told to check", "by its index"];

/// All messages, read only with the library's own calls, and whether it gave up partway.
fn messages(b: &[u8], way: usize) -> (Vec<Message>, bool) {
    use mcap::read::Options::*;
    let mut out = vec![];
    if way == 2 {
        let Ok(Some(s)) = mcap::Summary::read(b) else { return (out, true) };
        for c in &s.chunk_indexes { let Ok(m) = s.stream_chunk(b, c) else { return (out, true) }; for m in m { let Ok(m) = m else { return (out, true) }; out.push((m.channel.id, m.log_time, m.data.into_owned())); } }
        return (out, false);
    }
    let o = if way == 1 { ValidateChunkCrcs.into() } else { Default::default() };
    let Ok(s) = mcap::MessageStream::new_with_options(b, o) else { return (out, true) };
    for m in s { match m { Ok(m) => out.push((m.channel.id, m.log_time, m.data.into_owned())), Err(_) => return (out, true) } }
    (out, false)
}

/// Changes one byte at a time in a copy of the file and reads everything back.
pub fn damage(path: &str, tries: usize, seed: u64) {
    let whole = std::fs::read(path).unwrap();
    let good: Vec<Vec<Message>> = (0..3).map(|w| messages(&whole, w)).map(|(m, failed)| { assert!(!failed); m }).collect();
    assert!(!good[0].is_empty() && good[0] == good[1] && good[1] == good[2]);
    let mut x = Chance(seed * 7919 + 1);
    // Refused, no harm, wrong values, rows missing.
    let mut tally = [[0; 4]; 3];
    for _ in 0..tries {
        let mut b = whole.clone();
        let at = x.next(whole.len() as u64) as usize;
        b[at] ^= 1 + x.next(255) as u8;
        for w in 0..3 {
            let r = apart(|| { let (got, failed) = messages(&b, w); if failed { 0 } else if got == good[w] { 1 } else if got.len() < good[w].len() { 3 } else { 2 } });
            tally[w][r.unwrap_or(0) as usize] += 1;
        }
    }
    for (t, how) in tally.iter().zip(WAYS) { println!("{path}\t{how}\trefused {}\tno harm {}\twrong values {}\trows missing {}", t[0], t[1], t[2], t[3]); }
}
