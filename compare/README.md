# Checking Slab against the others

These scripts check Slab against Rerun, MCAP and Parquet, and time them. This page has what they found, then [how to run them](#the-scripts).

The newest timings aren't here. They're on [the page](../site/README.md), which has [scripts of its own](../site/bench/README.md).

## Same data, same answers

These are from the build of 25 December 2026. Not all of them have been repeated since.

| What we checked | Result |
|---|---|
| Every value stored in 7 real `.rrd` files | All the same |
| 165,253 answers for single fields, against Rerun's engine | All the same |
| 215 random tables, against Rerun's engine. Earlier builds did 3,700 more. | Every cell the same |
| 2,000 video clips in made-up files with all five codecs | All right |
| 53 rare or broken `.rrd` files | Either both sides gave the same values, or both refused |
| 78,750 messages from 5 real MCAP files | Every byte the same |
| 1,000 random shapes of table out to Parquet, 20.8 million cells | All the same in pyarrow and DataFusion |

Compared with what Rerun's *reader* returns, 3 of the 7 files have 7, 36 and 7 differences. All are in saved screen layouts, which Rerun upgrades to its newest version when it opens an old file.

**Where Rerun is odd:**

- When a path is cleared along with everything below it, Rerun's engine is inconsistent about what the lower paths show afterwards. Ours keeps them cleared until a new value arrives.
- One damaged H.265 frame crashed Rerun's keyframe detector, and Python with it.
- When nothing in a table uses the chosen clock, Rerun returns empty times or no rows. We left those tables out.

## Damage and crashes

**One bad byte:** we flipped one random byte in a robot arm recording, 175 times each way, then read the file back.

| | Wrong values, no error | Stopped with an error | No harm done |
|---|---|---|---|
| `.rrd`, front to back | **73** | 101 | 1 |
| `.rrd`, using its index | **86** | 87 | 2 |

**Ours has never returned a wrong value** in any of these tests, and a full check noticed every flip.

**Cut-off files:** both keep every finished chunk.

**Crashes while recording:** 24 `kill -9`s and 126 simulated power cuts on that build lost nothing that had been reported as saved. Earlier builds had over 200 more kills, plus a full disk, with the same result.

**Killed or failed imports:** 27 kills and 5 runs that hit a file size limit never harmed the file that was there before.

## Live recording

One thread takes data in, one saves it, and one asks 60 questions a second and checks every answer. There are 100 channels with 10 values per row, plus cameras. This was one minute at 10 times the target rate, about 10 million values a second, with memory capped at 500 MB:

| | |
|---|---|
| Rows saved, all with the right values | 60,030,600 |
| Wrong answers | 0 of 3,585 |
| Answers slower than one frame (16 ms) | 7, the slowest 22 ms |
| Furthest behind on taking data in | 17 ms |
| Longest a row waited to be safe on disk | 1.2 s |
| Memory the program used, without the OS's file cache | 186 MB |

How many answers are slow depends on the disk. The same minute had 0 in one earlier run and 281 in another.

**A setting the app will need:** without `MALLOC_MMAP_THRESHOLD_` (see `capped.sh`), the C library holds on to 60–80 MB after it's freed.

## Do the tests work?

There are about 270, and they take a few minutes. To check them, we broke the code on purpose, one change at a time:

| What we broke | Ways | Missed at first | Missed now |
|---|---|---|---|
| Everything before that | 50 | 7 | 0 |
| MCAP import, and `.rrd` and Parquet files | 26 | 8 | 0 |
| Tools, what goes in an export, and working in pieces | 158 | about 30 | 0 |
| Unfinished recordings | 45 | 5 | 1, which changes nothing |
| `compare` and pipes | 56 | 11 | 0 |

"Now" counts the scripts here as well as the tests. Closing the gaps turned up two real bugs, both fixed: `check` didn't notice damaged names in the index, and decimals counted in tens or thousands came out mislabelled.

**This computer has faulty memory.** It flips a single bit now and then, which we've caught in plain C programs too. So if one check fails and then passes on the same files, the hardware is the likely cause. `verify` now says whether memory, the file or the check itself was at fault.

## The scripts

Each one starts with a note on how to run it. The main ones:

| Script | Checks |
|---|---|
| `same.py` | Every value against Rerun's reader |
| `referee.py` | Answers against Rerun's query engine |
| `tables.py` | Tables against Rerun's query engine |
| `clips.py` | Keyframes and video clips |
| `odd.py` | Rare and broken `.rrd` files, there and back |
| `awkward.py` | Makes the awkward recordings for the two query checks |
| `messages.py` | MCAP files there and back, broken ones too |
| `pipes.py` | Every command with `-`: broken input, full disks, and being killed |
| `mutants.py` | Breaks `compare` and the pipes on purpose, to see if the tests notice |
| `speed.py` | `compare` and pipes against `rerun rrd`, for time and memory |
| `mcap_back.py` | `.rrd` files to MCAP and back |
| `rest_back.py` | Odd readings that Python made up: to MCAP and back, and to Parquet |
| `killed.py` | What's left when an export is killed, or the disk is full |
| `tools.py`, `tools_killed.py` | Splitting, filtering and combining, against Rerun's own tools, and when they're killed |
| `rrd_back.py` | `.rrd` files there and back |
| `rrd_killed.py` | What's left when an `.rrd` import or export is killed |
| `parquet_back.py`, `parquet_shapes.py` | Parquet files, read by two libraries that aren't ours |
| `race.py` | Size and speed against Rerun's Rust code, which you build first in `native/` |
| `encode.py` | How fast recordings are packed, against Rerun's Rust code |
| `record.py` | How fast a flight log is recorded, against Rerun's Rust and C++ libraries |
| `damage.py`, `cut.py` | Damaged and cut-off files |
| `crash.py` | Kills and simulated power cuts |

`native/` holds the Rust program that times Rerun's own code, and Parquet and MCAP. The notes at the top of `main.rs` list its commands. `cpp/` holds two small programs that record with Rerun's and MCAP's C++ libraries. `CMakeLists.txt` says how to build the first, and the top of `mcap.cpp` the second. `mcap/` writes the rows of our live test with MCAP's Rust library.

They need `rerun-sdk[catalog]`, `pyarrow`, `numpy`, and `av` for video. `messages.py`, `mcap_back.py` and `rest_back.py` need `mcap`, and the Parquet ones need `datafusion`. `race.py` also needs Rust. Rerun's command line turns on anonymous analytics the first time it runs. `rerun analytics disable` turns it off.

**Data:** [Nominal's quadrotor log](https://huggingface.co/datasets/nominal-io/px4-ulog-quadrotor), [PX4's sample log](https://github.com/PX4/pyulog/tree/main/test), Rerun's public example recordings, and public MCAP samples.
