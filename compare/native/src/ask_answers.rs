//! Commands for `compare/src/answers*.blood`: Rerun's side of every comparison of values, answers, tables and video.
//!
//!     rerun-native values FILE.rrd OUT [front|index|raw]     every value in it, in the form `slab dump` writes. `front`
//!                                                            reads front to back with Rerun's decoder, `index` loads
//!                                                            chunks by the index, and `raw` unpacks the stored Arrow
//!                                                            without any of Rerun's code, so nothing is upgraded.
//!                                                            Prints how many chunks there were.
//!     rerun-native fields FILE.rrd...                        what there is to ask about. See `recording.rs`
//!     rerun-native answers QUESTIONS OUT FILE.rrd...         what `slab ask` writes for the same questions, from Rerun's
//!                                                            query engines. Prints `us=` for the engine's time, and
//!                                                            `apart=`, how often its two engines disagree
//!     rerun-native tables LIST FILE.rrd...                   what `slab table` writes for the same questions. Each line
//!                                                            of LIST has a question, Slab's answer and where to write.
//!                                                            Prints `us=` for each table
//!     rerun-native awkward SEED OUT.rrd...                   makes a recording that's hard to answer questions about,
//!                                                            spread over some files. See `awkward.rs`
//!     rerun-native make-clips OUT.rrd SEED VIDEO.mp4...      videos in all five codecs, logged in awkward
//!                                                            ways, and broken frames. Prints what's in it
//!     rerun-native keyframes FILE.rrd                        which frames Rerun's own detector calls keyframes. See
//!                                                            `video.rs`
//!
//! Several files are parts of one recording.
mod answers;
mod awkward;
mod plain;
mod random;
mod recording;
mod tables;
mod values;
mod video;

pub use plain::plain;

/// What went wrong, in words. The command prints it and ends with exit code 1.
pub type Res<T> = Result<T, String>;

pub fn say<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ { move |e| format!("{what}: {e}") }

/// Runs the command, or says it isn't one of these.
pub fn main(a: &[String]) -> bool {
    let done = match a[0].as_str() {
        "values" if a.len() >= 3 => values::write(&a[1], &a[2], a.get(3).map_or("front", |s| s.as_str())),
        "fields" if a.len() >= 2 => recording::fields(&a[1..]),
        "answers" if a.len() >= 4 => answers::write(&a[1], &a[2], &a[3..]),
        "tables" if a.len() >= 3 => tables::write(&a[1], &a[2..]),
        "awkward" if a.len() >= 3 => awkward::write(&a[1], &a[2..]),
        "make-clips" if a.len() >= 4 => video::make(&a[1], &a[2], &a[3..]),
        "keyframes" if a.len() == 2 => video::keyframes(&a[1]),
        _ => return false,
    };
    if let Err(e) = done { eprintln!("{}: {e}", a[0]); std::process::exit(1); }
    true
}
