<div align="center">

<h1>
  <img src="assets/banner.png" width="598" alt="Slab">
</h1>

**A recording format for robots.**

Read one sensor without unpacking the rest of the recording.<br>
Smaller and faster to read than Rerun's `.rrd`.

[Live page](https://anveld-dev.github.io/slab/) · [Quickstart](#quickstart) · [Benchmarks](#benchmarks) · [How it works](#how-it-works) · [Commands](#commands) · [Limits](#limits) · [Library](#use-it-as-a-library)

[![bandage](https://github.com/anveld-dev/slab/actions/workflows/bandage.yml/badge.svg)](https://github.com/anveld-dev/slab/actions/workflows/bandage.yml)
![Blood 0.0.29](https://img.shields.io/badge/Blood-0.0.29-15171a)
[![License: MIT](https://img.shields.io/badge/license-MIT-15171a)](LICENSE)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/demo-dark.svg">
  <img src="assets/demo-light.svg" alt="slab in a terminal. It imports a 4.1 MB drone flight from .rrd as 1.5 MB, takes out one gyroscope field, cuts the flight in three, joins it again, and confirms that the result is the same.">
</picture>

</div>

The 4.1 MB drone log above takes 1.5 MB right after import. Keep just one gyroscope axis
and it's 131.2 KB. Split the full log in three and join it again, and `slab compare`
confirms that all 101,164 rows match.

## Quickstart

Build from source on Linux. You need [Blood](https://blood-lang.org) 0.0.29, Clang 16+ and lld
(`sudo apt install clang lld` on Ubuntu).

```sh
git clone https://github.com/anveld-dev/slab.git && cd slab
blood pkg fetch                                # once, for Blood's own `tls`
blood build slab.tool.main --release -o slab   # writes ./slab
```

Try a recording from Rerun 0.24 or newer. Migrate [older files](tool/README.md#in-and-out) first.

```sh
./slab import run.rrd run.slab     # or mcap-import, for an MCAP
./slab info run.slab               # what's in it
./slab check run.slab              # verify every byte
./slab export run.slab back.rrd    # and back to Rerun
```

## Benchmarks

We saved seven recordings in all three formats and checked every value. Reads used one thread
with the files already in memory. Slab sizes are after `slab tidy`.

| | `.rrd` | MCAP (Zstd) | Slab |
| --- | ---: | ---: | ---: |
| Total size, 7 recordings | 356 MB | 331 MB | **326 MB** |
| Read one field per recording, total | 25.4 ms | 92.7 ms | **2.7 ms** |
| Read all 7 recordings, total | 131 ms | 175 ms | **76 ms** |
| Look up a value, 7-recording average | 130 µs | 170 µs | **10 µs** |
| Jump to a frame, 7-video average | 282 µs | 226 µs | **91 µs** |
| Build 21 tables, total | 7,126 ms | 463 ms | **80 ms** |
| Record row by row, rows/s | 1.08M | 2.78M | **5.93M** |
| Record in batches, rows/s | 3.84M | 3.31M | **19.0M** |

**Tables.** Rerun builds a finished Arrow table. Slab and MCAP
return values and row numbers. In an earlier test, building the full tables doubled Slab's time.

Across 89 tests, Slab won all 89 against `.rrd`. Against MCAP with Zstd, it won 82
and lost 7.

- **File size.** The three recordings without images took 2.8 to 3.9 times as much space
  in `.rrd` as in Slab. The two dominated by H.264 video or JPEGs shrank by just 3 to 4%.
- **Where MCAP wins.** Slab files were 5% larger for the humanoid and 13% larger for the simulated
  arm. MCAP used less memory and took less time per call to log a single row. Uncompressed
  MCAP often read faster, at 1.2 to 8.5 times the size of Slab.

[Charts by recording](https://anveld-dev.github.io/slab/#benchmarks) · [Raw results](site/data/results.json) · [Run the benchmarks](site/bench/README.md)

<details>
<summary>How we measured and what's unfair</summary>

- We ran the tests on 27 December 2026 on a Ryzen 9 5900XT with Rerun 0.47.0.
  Other jobs were running. We report each format's best of at least seven rounds.
  A timing win must also hold in the middle round. Times within 10% count as ties.
- We took the better `.rrd` result before or after `rerun rrd optimize`. Video jumps use
  only the optimized file. For the two-arm video, MCAP uses its own clock.
- Each lookup or jump time is the average of seven medians, each over 1,000 queries.
  For whole files, MCAP stops at messages. Slab and Rerun also unpack the fields.
- We recorded the drone log five times, one row at a time or in batches of 1,000.
  The rates measure rows handed to the operating system.
- We built Slab and picked the tests. [More on the trade-offs](site/bench/README.md#how-we-measured).

</details>

## How it works

Slab keeps Rerun's paths, fields, clocks and row IDs. A row can have a timestamp on several
clocks, or none if it applies to the whole recording.

| | `.rrd` | Slab |
| --- | --- | --- |
| **Layout** | A chunk's fields are packed together | Each field has its own column. Read a joint angle without unpacking camera images |
| **Compression** | LZ4 for the whole chunk, if it saves enough | The best of several number encodings for each column, then LZ4, Zstd or neither |
| **Checksums** | Index only | Everything, down to 16 KB pieces |
| **Index** | At the end, once the file is closed | Saved in parts while recording. `slab tidy` puts it at the front and leaves a spare at the end |
| **Smallest and largest values** | Clocks only | Every number column |

A file can hold several recordings, saved screen layouts, nested values up to 16 levels deep
and video with keyframes marked. Slab stores ROS 1, ROS 2 and Protobuf messages as fields
and can reproduce the original bytes.

### Same answers as Rerun

Slab preserved every stored value in the seven `.rrd` files. We compared 165,253 single-field
queries and 215 random tables with Rerun's query engine. [Every answer matched](compare/README.md#same-data-same-answers).
Rerun upgrades old screen layouts when it reads them. Slab keeps them as recorded.

### Damaged files

We took one recording in both formats and [flipped one bit at a time](https://anveld-dev.github.io/slab/#flip) every 750 bytes.
The `.rrd` reader returned a wrong value without an error
about three times in four. Slab never did in these tests.

| Full check | Flips detected |
| --- | ---: |
| `rerun rrd verify` | 28 of 1,997 |
| `slab check` | 1,285 of 1,285 |

We also [killed the recorder 24 times and simulated 126 power cuts](compare/README.md#damage-and-crashes).
Slab kept everything it had reported as saved. You can open an [unfinished recording](tool/README.md#unfinished-recordings)
without repairing it first.

## Commands

Put `slab` on your `PATH` for these examples, or use `./slab` as above.

### In and out

| Format | Import | Export |
| --- | --- | --- |
| Rerun `.rrd` | `slab import` | `slab export` to open the recording in Rerun's viewer |
| MCAP | `slab mcap-import` | `slab mcap-export` preserves messages, attachments and notes. Other data goes in as JSON |
| Parquet | Not supported | `slab parquet` writes one file per path |

Use `slab info` to see what's in a file and `slab check` to check every byte.
Exports replace the old file only when the new one is complete.
[What each format loses and which files Slab refuses](tool/README.md#in-and-out).

### Cut, join and compare

```sh
slab split run.slab -o parts --every 10s             # or --parts 4, or --at 2m30s
slab filter run.slab -o arm.slab --keep /right/arm   # by path, field, clock or time
slab combine parts/*.slab -o whole.slab              # what's in more than one goes in once
slab compare run.slab whole.slab                     # exits with 0 if they hold the same data
```

Each part starts with the last known values and includes video from the last keyframe.
`combine` accounts for the overlap. `compare` exits with 0 for equal data, 1 for differences
and 2 for an error. Use `--help` on any of [these four commands](tool/README.md#the-four-tools).

### Pipes and cloud storage

Use `-` for [standard input or output](tool/README.md#pipes).

```sh
slab import - - < run.rrd | slab filter - --keep /camera -o camera.slab
```

`info`, `ask`, `table` and `clips` fetch only the parts they need over HTTPS. Signed links work,
but [Blood's TLS hasn't been audited](tool/README.md#from-cloud-storage). Don't use it for secrets.

```sh
slab info https://BUCKET.s3.amazonaws.com/run.slab
```

<details>
<summary>Maintenance, queries and recording tests</summary>

```sh
slab tidy IN OUT [remark]               # merge small chunks, and redo keyframe marks
slab repair IN OUT [remark]             # save what's left of a damaged or unfinished file
slab ask QUESTIONS ANSWERS FILE...      # single values, or every value in a stretch of time
slab table QUESTIONS ANSWERS FILE...    # many fields at once
slab clips QUESTIONS ANSWERS FILE...    # video for a moment
slab record LOG.bin OUT 60 1 64 100     # live test: seconds, speed, memory in MB, sync every ms
```

`ask`, `table` and `clips` are made for scripts. Their formats are described in
[bench.blood](tool/bench.blood), [answers_tables.blood](compare/src/answers_tables.blood) and
[answers_clips.blood](compare/src/answers_clips.blood).

</details>

## Limits

Slab has no viewer. Export to `.rrd` and open it in Rerun. There's no SQL support,
and the library is only available in Blood.

- **Format updates.** A new version may need you to import a recording again, so keep the original.
- **Live recording.** You can't add channels or watch from another process while recording.
  Tables and latest-value queries work only on files.
- **Cloud storage.** No S3 keys or proxies. An unfinished file needs one request per index part,
  about 130 requests for 2 GB.
- **Memory.** Slab reads whole blocks. The largest block sets a lower bound on memory use.
- **Speed.** Parquet was faster for one field, one value and video in our last comparison
  on 24 December 2026.

<details>
<summary>Query limits and untested cases</summary>

- Slab combines clocks with the same name across files without checking their units.
- A table can't return several rows for the same moment.
- Slab keeps `AssetVideo` files and frame references but doesn't look inside them.
  It also keeps JSON messages whole.
- We haven't tested real power cuts, hours-long recordings, slower disks or other computers.

</details>

## Use it as a library

Add Slab to your `package.blood`, then run `blood pkg lock` to pin the newest commit.

```blood
deps: [Dep {
    name: "slab"
    source: .Git { url: "https://github.com/anveld-dev/slab.git", branch: "main" }
    caps: [.Clock, .Env, .Fs, .Net, .Random, .Scheduler, .Stdio]
    allow_ffi: true
}]
ffi: .Some { value: Ffi {} }
grants: [Grant { via: ["slab", "tls"], source: .Blood, caps: [.Fs] }]
```

<details>
<summary>Write a recording and read it back</summary>

```blood
namespace app

pub fn main() fails { std.os.Errno, std.sys.IoError, slab.Damaged, slab.Unsupported, slab.Refused } {
    provide { std.sys.Host, std.os.Libc, slab.Mem } {
        // An arm with one clock and one field, and two rows of it.
        let arm: slab.Schema = slab.Schema.new("/arm")
        arm.clock("time")
        arm.field("angle", "deg", .F64)
        let times: slab.Column = slab.Column.new(.I64)
        let angles: slab.Column = slab.Column.new(.F64)
        for (t, a) in [(0i64, 12.5f64), (1_000_000_000, 13.0)] { times.push_bits(t.to_u64()); angles.push_bits(a.to_bits()) }

        // Every file needs a random ID.
        let w: slab.Writer = slab.Writer.new(std.bytes.load_u64_le(std.sys.Random.bytes(8)?, 0), 64)
        let channel: u32 = w.describe(arm)?
        let _ = w.add(channel, [times, angles])?
        w.close()?
        std.sys.Fs.write("arm.slab", w.take())?

        // Where was the arm at half a second?
        let parts: Vec<slab.Part> = [slab.Part.load("arm.slab")?]
        defer slab.close_all(move parts)
        let angle: slab.Name = slab.Name { app: "", recording: "", path: "/arm", field: "angle", is_layout: false }
        if slab.latest(parts, angle, "time", 500_000_000, true)? is .Some(found) {
            std.sys.Stdio.eprintln("${std.f64.from_bits(found.value.bits(0))} deg")    // 12.5 deg
        }
    }
}
```

</details>

<details>
<summary>Filter and combine</summary>

`slab filter` and `slab combine` call these. `parts` are open files, as above. A new file replaces what's there.

```blood
// Everything under /arm, at any time. To keep only some of the time, name a clock and give the stretches.
let some: slab.Choice = slab.Choice.new()
some.keep.push("/arm")
let _ = slab.filter(mut parts, "arm.slab", some, "", [], false, false)?

// One file. Refuses if a clock counts different things in them.
let _ = slab.combine(mut parts, "whole.slab", false)?
```

</details>

## Develop

```sh
blood test --release && bandage .
```

Tests stop after 30 seconds each. On a busy computer a few need longer, and the output says how to rerun them.
[AGENTS.md](AGENTS.md) has the rest of the rules, and [bandage](https://github.com/anveld-dev/bandage) finds dead code.

### What's where

| Folder | What's in it |
| --- | --- |
| `src/` | The library, with its tests |
| `index/` | `slab.index`, which finds what is where in a finished recording from its first bytes. It needs nothing but `std` |
| `tool/` | The `slab` program, and [what it does](tool/README.md) |
| `compare/` | [`bench`](compare/README.md), which checks Slab against Rerun, MCAP and Parquet, and times them |
| `site/` | [The live page](site/README.md), with the newest timings |

## License

[MIT](LICENSE). The page's fonts have [their own](site/fonts).
