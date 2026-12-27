//! Commands for `compare/src/trips*.blood`: what's really in an `.rrd` or an MCAP, read by code that isn't Slab's.
//! Nothing is judged here. Everything is written to OUT in a plain form that `trips_facts.blood` reads.
//!
//!     rerun-native trips-chunks FILE.rrd OUT HOW      every chunk, then every index at the end of the file. HOW is `rows`
//!                                                     for a sum of every value, `whole` for a sum of every column, or
//!                                                     `reader` for sums of columns as Rerun's own reader returns them,
//!                                                     which may bring old ones up to date. The others unpack the stored
//!                                                     Arrow without any of Rerun's code. Prints how many there were.
//!     rerun-native trips-mcap FILE.mcap OUT EVERY     every channel, message, attachment and note, read with the `mcap`
//!                                                     crate, in the order they're in the file. Of every EVERYth message
//!                                                     the data too, or of none if it's 0. Prints how many messages.
//!     rerun-native trips-odd FOLDER                   `base.rrd`, and Arrow tables with rare things in them (`*.arrow`),
//!                                                     for `trips_odd.blood` to make `.rrd` files of
mod chunks;
mod mcaps;
mod odd;

use crate::ask_answers::say;

/// Runs the command, or says it isn't one of these.
pub fn main(a: &[String]) -> bool {
    let done = match a[0].as_str() {
        "trips-chunks" if a.len() == 4 => chunks::write(&a[1], &a[2], &a[3]),
        "trips-mcap" if a.len() == 4 => a[3].parse().map_err(say("EVERY")).and_then(|n| mcaps::write(&a[1], &a[2], n)),
        "trips-odd" if a.len() == 2 => odd::write(&a[1]),
        _ => return false,
    };
    if let Err(e) = done { eprintln!("{}: {e}", a[0]); std::process::exit(1); }
    true
}

// ---- The plain form ----

/// Numbers are little-endian, texts and bytes have their length in front in 4 bytes, and lists how many there are.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn byte(&mut self, x: u8) { self.0.push(x); }
    fn count(&mut self, n: usize) { self.0.extend_from_slice(&u32::try_from(n).expect("4 GB in one piece").to_le_bytes()); }
    fn long(&mut self, x: u64) { self.0.extend_from_slice(&x.to_le_bytes()); }
    fn bytes(&mut self, b: &[u8]) { self.count(b.len()); self.0.extend_from_slice(b); }
    fn text(&mut self, s: &str) { self.bytes(s.as_bytes()); }
    fn sum(&mut self, b: &[u8]) { self.0.extend_from_slice(&sum(b)); }

    /// Pairs of texts, sorted by name.
    fn notes<'a>(&mut self, l: impl Iterator<Item = (&'a String, &'a String)>) {
        let mut l: Vec<_> = l.collect();
        l.sort();
        self.count(l.len());
        for (k, v) in l { self.text(k); self.text(v); }
    }
}

/// The first half of a SHA-256.
fn sum(b: &[u8]) -> [u8; 16] { use sha2::Digest as _; sha2::Sha256::digest(b)[..16].try_into().unwrap() }
