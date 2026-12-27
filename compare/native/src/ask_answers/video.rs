//! `rerun-native make-clips` and `keyframes`: videos logged in awkward ways, and which frames start a clip.
use super::{Res, random::Random, recording, say};
use arrow::array::{Array, ArrayRef, AsArray as _};
use arrow::datatypes::{DataType, UInt8Type, UInt32Type};
use re_chunk::TimeColumn;
use re_sdk::{RecordingStream, RecordingStreamBuilder};
use re_sdk_types::{archetypes::VideoStream, components::VideoCodec};
use re_video::VideoDataDescription;
use std::collections::BTreeMap;

const CODECS: [(&str, VideoCodec); 5] = [("H264", VideoCodec::H264), ("H265", VideoCodec::H265), ("VP8", VideoCodec::VP8), ("VP9", VideoCodec::VP9), ("AV1", VideoCodec::AV1)];

fn theirs(c: VideoCodec) -> re_video::VideoCodec {
    match c { VideoCodec::H264 => re_video::VideoCodec::H264, VideoCodec::H265 => re_video::VideoCodec::H265, VideoCodec::VP8 => re_video::VideoCodec::VP8, VideoCodec::VP9 => re_video::VideoCodec::VP9, VideoCodec::AV1 => re_video::VideoCodec::AV1 }
}

// ---- Which frames are keyframes ----

/// A line for each path with video: the path, the codec's number, and a letter per frame, in the order they were
/// logged. `Y` is a keyframe and `N` isn't. `?` looks like the start of a video but its settings make no sense, and `!`
/// crashes Rerun's detector.
pub fn keyframes(file: &str) -> Res<()> {
    let r = recording::open(&[file.to_owned()])?;
    let mut codecs: BTreeMap<String, u32> = BTreeMap::new();
    let mut frames: BTreeMap<String, Vec<(re_chunk::RowId, Option<Vec<u8>>)>> = BTreeMap::new();
    for c in &r.chunks {
        let path = c.entity_path().to_string();
        for x in c.components().values() {
            let cells = &x.list_array;
            let first = |i: usize| if cells.is_valid(i) && cells.value_length(i) > 0 { Some(cells.value(i)) } else { None };
            match x.descriptor.component.as_str() {
                "VideoStream:codec" => if let Some(v) = (0..cells.len()).find_map(first) { codecs.entry(path.clone()).or_insert(v.as_primitive::<UInt32Type>().value(0)); },
                "VideoStream:sample" if !c.is_static() => for (i, id) in c.row_ids_slice().iter().enumerate() { frames.entry(path.clone()).or_default().push((*id, first(i).map(|v| blob(&v)).transpose()?)); },
                _ => {}
            }
        }
    }
    for (path, mut v) in frames {
        v.sort_by_key(|x| x.0);
        let number = *codecs.get(&path).ok_or(format!("{path} doesn't say its codec"))?;
        let codec = CODECS.iter().find(|c| c.1 as u32 == number).ok_or(format!("{path} has a codec we don't know, {number:#x}"))?.1;
        println!("{path}\t{number}\t{}", detect_all(&v.into_iter().map(|x| x.1).collect::<Vec<_>>(), codec)?);
    }
    Ok(())
}

/// The first value of a row, which is a frame.
fn blob(v: &ArrayRef) -> Res<Vec<u8>> {
    match v.data_type() {
        DataType::List(_) => Ok(v.as_list::<i32>().value(0).as_primitive_opt::<UInt8Type>().ok_or("a frame that isn't bytes")?.values().to_vec()),
        DataType::Binary => Ok(v.as_binary::<i32>().value(0).to_vec()),
        DataType::LargeBinary => Ok(v.as_binary::<i64>().value(0).to_vec()),
        t => Err(format!("a frame of {t}")),
    }
}

/// An H.265 frame without the units a decoder skips: those with the bit set that has to be zero, and those of a type from 48
/// on, which the standard leaves to others. Rerun's detector uses the first and gives up at the second, so without this it
/// differs from FFmpeg on some damaged frames. Real ones have neither.
fn for_decoder(frame: &[u8]) -> Vec<u8> {
    let mut starts: Vec<usize> = (0..frame.len().saturating_sub(3)).filter(|i| frame[*i..].starts_with(&[0, 0, 1])).collect();
    let mut out = frame[..starts.first().copied().unwrap_or(frame.len())].to_vec();
    starts.push(frame.len());
    for w in starts.windows(2) { let head = frame[w[0] + 3]; if head & 0x80 == 0 && head >> 1 < 48 { out.extend(&frame[w[0]..w[1]]); } }
    out
}

fn detect(frame: &[u8], codec: VideoCodec) -> u8 {
    let kept = if codec == VideoCodec::H265 { for_decoder(frame) } else { frame.to_vec() };
    match re_video::is_start_of_gop(&kept, theirs(codec)) { Ok(true) => b'Y', Ok(false) => b'N', Err(_) => b'?' }
}

/// Some damaged frames crash Rerun's detector, so another process does it. When that one ends early, the frame it was
/// looking at is to blame, and a new one goes on after it.
fn detect_all(frames: &[Option<Vec<u8>>], codec: VideoCodec) -> Res<String> {
    let mut out: Vec<u8> = vec![];
    while out.len() < frames.len() {
        let mut ends = [0; 2];
        if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 { return Err("no pipe".into()); }
        // This program has no other threads, so the copy can do anything.
        let child = unsafe { libc::fork() };
        if child < 0 { return Err("can't start another process".into()); }
        if child == 0 { look(&frames[out.len()..], codec, ends[1]); }
        unsafe { libc::close(ends[1]); }
        let mut said = vec![];
        let read = std::io::Read::read_to_end(&mut unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(ends[0]) }, &mut said);
        unsafe { libc::waitpid(child, std::ptr::null_mut(), 0); }
        read.map_err(say("the detector"))?;
        out.extend(said);
        if out.len() < frames.len() { out.push(b'!'); }
    }
    String::from_utf8(out).map_err(say("the detector"))
}

/// The other process: writes a letter for each frame as soon as it knows, and never returns.
fn look(frames: &[Option<Vec<u8>>], codec: VideoCodec, to: i32) -> ! {
    unsafe {
        libc::dup2(libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY), 2);
        // A crash is expected here, so don't leave a dump of the memory behind.
        libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 });
        for f in frames {
            let letter = f.as_ref().map_or(b'N', |f| detect(f, codec));
            if libc::write(to, (&raw const letter).cast(), 1) != 1 { break; }
        }
        libc::_exit(0)
    }
}

// ---- Awkward videos ----

/// How much video each path gets. It's asked for hundreds of times.
const BYTES: usize = 1_500_000;

/// Stretches of video that start with a keyframe, by codec.
fn stretches(films: &[String]) -> Res<BTreeMap<&'static str, Vec<Vec<Vec<u8>>>>> {
    let mut out: BTreeMap<&'static str, Vec<Vec<Vec<u8>>>> = BTreeMap::new();
    for name in films {
        let b = std::fs::read(name).map_err(say(name))?;
        let v = VideoDataDescription::load_mp4(&b, name).map_err(say(name))?;
        let Some(codec) = CODECS.iter().find(|c| theirs(c.1) == v.codec) else { continue };
        let all = out.entry(codec.0).or_default();
        let source = re_video::player::VideoSliceSource(&b);
        for (i, s) in v.samples.iter_indexed().filter_map(|(i, s)| Some((i, s.sample()?))) {
            let chunk = s.get(&source, i).ok_or(format!("{name} has an empty frame"))?;
            if s.is_sync { all.push(vec![]); }
            all.last_mut().ok_or(format!("{name} doesn't start with a keyframe"))?.push(v.sample_data_in_stream_format(&chunk).map_err(say(name))?);
        }
    }
    for (name, _) in CODECS { if !out.contains_key(name) { return Err(format!("none of the videos is {name}, and every codec is needed: H264, H265, VP8, VP9 and AV1")); } }
    Ok(out)
}

/// A video with a keyframe every `gop` frames, or only one if that's more than there are. The start of a stretch
/// is a video too. With only one keyframe the frames after it go round again, which looks wrong but still decodes the
/// same way each time.
fn cut(from: &[Vec<Vec<u8>>], gop: usize, r: &mut Random) -> Vec<Vec<u8>> {
    let enough = |v: &[Vec<u8>]| v.len() >= 150 || (v.len() >= 24 && v.iter().map(Vec::len).sum::<usize>() >= BYTES);
    let mut out: Vec<Vec<u8>> = vec![];
    if gop >= 150 {
        let longest = from.iter().max_by_key(|s| s.len()).unwrap();
        out.push(longest[0].clone());
        for f in longest[1..].iter().cycle() { if enough(&out) { break; } out.push(f.clone()); }
    }
    while !enough(&out) { let s = r.of(from); out.extend(s.into_iter().take(gop)); }
    out
}

/// Every codec in every awkward way, and 1,500 broken frames of each.
pub fn make(out: &str, seed: &str, films: &[String]) -> Res<()> {
    let mut r = Random::new(seed.parse().map_err(say(seed))?);
    let from = stretches(films)?;
    let rec = RecordingStreamBuilder::new("clips").recording_id("clips").save(out).map_err(say(out))?;
    for (name, codec) in CODECS {
        let gop = r.of(&[1, 7, 30, 200]);
        let frames = cut(&from[name], gop, &mut r);
        let keys: Vec<bool> = detect_all(&frames.iter().cloned().map(Some).collect::<Vec<_>>(), codec)?.bytes().map(|c| c == b'Y').collect();
        println!("{name} {} frames, {} keyframes, gop {gop}", frames.len(), keys.iter().filter(|k| **k).count());
        for style in ["plain", "marked", "wrong", "mixed", "overlap", "inline"] {
            let path = format!("{style}/{name}");
            rec.log_static(&*path, &VideoStream::new(codec)).map_err(say(&path))?;
            awkward(&rec, &path, style, &frames, &keys, &mut r).map_err(say(&path))?;
        }
        let clean: Vec<Vec<u8>> = if name == "H264" { frames.iter().map(|f| without_notes(f)).collect() } else { frames };
        let bad = broken(&clean, &keys, &mut r);
        let path = format!("broken/{name}");
        rec.log_static(&*path, &VideoStream::new(codec)).map_err(say(&path))?;
        send(&rec, &path, vec![column("n", (0..bad.len() as i64).collect())], bad).map_err(say(&path))?;
    }
    rec.flush_blocking().map_err(say(out))?;
    rec.disconnect();
    Ok(())
}

type Sent = re_sdk::RecordingStreamResult<()>;

fn column(name: &'static str, times: Vec<i64>) -> TimeColumn { TimeColumn::new_sequence(name, times) }

fn send(rec: &RecordingStream, path: &str, clocks: Vec<TimeColumn>, frames: Vec<Vec<u8>>) -> Sent { rec.send_columns(path, clocks, VideoStream::update_fields().with_many_sample(frames).columns_of_unit_batches()?) }

fn awkward(rec: &RecordingStream, path: &str, style: &str, frames: &[Vec<u8>], keys: &[bool], r: &mut Random) -> Sent {
    let n = frames.len();
    // In `mixed`, some moments have two frames.
    let times: Vec<i64> = (0..n as i64).map(|i| i * 100 - if style == "mixed" && i % 3 == 1 { 100 } else { 0 }).collect();
    let some = |rows: Vec<usize>| -> Sent { if rows.is_empty() { return Ok(()); } send(rec, path, vec![column("n", rows.iter().map(|i| times[*i]).collect())], rows.iter().map(|i| frames[*i].clone()).collect()) };
    if style == "overlap" {
        // Chunks whose times run through each other.
        for from in (0..n).step_by(24) { for odd in 0..2 { some((from + odd..n.min(from + 24)).step_by(2).collect())?; } }
        return Ok(());
    }
    if style == "inline" {
        // Only keyframes come with a mark, which makes them look like a different kind of row.
        for i in 0..n {
            rec.set_time_sequence("n", times[i]);
            let f = VideoStream::update_fields().with_sample(frames[i].clone());
            rec.log(path, &if keys[i] { f.with_is_keyframe(true) } else { f })?;
            if i % 9 == 0 { let _ = rec.flush_blocking(); }
        }
        return Ok(());
    }
    let pieces = r.of(&[0, 3, 40]);
    let mut cuts: Vec<usize> = r.some(pieces, n - 1).into_iter().map(|i| i + 1).collect();
    cuts.insert(0, 0);
    cuts.push(n);
    for w in cuts.windows(2) {
        let t = times[w[0]..w[1]].to_vec();
        let mut clocks = vec![column("n", t.clone())];
        if style == "mixed" { clocks.push(column("back", t.iter().map(|x| -x).collect())); }
        send(rec, path, clocks, frames[w[0]..w[1]].to_vec())?;
    }
    let marks: Vec<usize> = match style { "marked" => (0..n).filter(|i| keys[*i]).collect(), "wrong" => r.some(6, n), _ => return Ok(()) };
    let marked = VideoStream::update_fields().with_many_is_keyframe(vec![true; marks.len()]);
    rec.send_columns(path, [column("n", marks.iter().map(|i| times[*i]).collect())], marked.columns_of_unit_batches()?)
}

/// A frame of H.264 without its notes. The encoder puts hundreds of bytes about itself ahead of the settings, and the
/// broken frames would stop before they got to anything that matters.
fn without_notes(frame: &[u8]) -> Vec<u8> {
    let starts: Vec<usize> = (0..frame.len().saturating_sub(4)).filter(|i| frame[*i..].starts_with(&[0, 0, 0, 1])).chain([frame.len()]).collect();
    let notes = |unit: &[u8]| unit.len() > 4 && unit[4] & 31 == 6;
    starts.windows(2).map(|w| &frame[w[0]..w[1]]).filter(|unit| !notes(unit)).flatten().copied().collect()
}

/// A few flipped bits near the start, cut short, or run together.
fn broken(frames: &[Vec<u8>], keys: &[bool], r: &mut Random) -> Vec<Vec<u8>> {
    let real: Vec<&Vec<u8>> = frames.iter().zip(keys).filter(|(_, k)| **k).map(|(f, _)| f).collect();
    (0..1500).map(|_| {
        let from = if r.chance(0.7) { real[r.below(real.len())] } else { &frames[r.below(frames.len())] };
        let mut g = from[..from.len().min(r.of(&[12, 40, 400]))].to_vec();
        for _ in 0..r.of(&[0, 1, 1, 2, 5]) { let end = g.len().min(r.of(&[4, 12, 60])); let i = r.below(end); g[i] ^= 1 << r.below(8); }
        if r.chance(0.3) { g.truncate(r.of(&[1, 5, 9, 10, 11, 20, 400])); }
        if r.chance(0.1) { let more = &frames[r.below(frames.len())]; g.extend(&more[..more.len().min(50)]); }
        g
    }).collect()
}
