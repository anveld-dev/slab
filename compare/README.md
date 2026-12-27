# Checking Slab against the others

`bench` checks Slab against Rerun, MCAP and Parquet, and times them. This page has what it found, then [how to run it](#running-it).

The newest timings aren't here. They're on [the page](../site/README.md), and [`bench` makes them too](../site/bench/README.md).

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
| 1,000 random shapes of table out to Parquet, 19.9 million cells | All the same in Arrow's C++ library and the `parquet` crate |

Compared with what Rerun's *reader* returns, 3 of the 7 files have 7, 36 and 7 differences. All are in saved screen layouts, which Rerun upgrades to its newest version when it opens an old file.

**Where Rerun is odd:**

- When a path is cleared along with everything below it, Rerun's engine is inconsistent about what the lower paths show afterwards. Ours keeps them cleared until a new value arrives.
- One damaged H.265 frame crashed Rerun's keyframe detector, and the program with it.
- In H.265, its detector stops at a unit type it doesn't know, and uses units that have the bit set that must be zero. Slab skips both, as FFmpeg does. Only damaged frames have them, and `clips` takes them out before it compares.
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

"Now" counts the checks here as well as the tests. Closing the gaps turned up two real bugs, both fixed: `check` didn't notice damaged names in the index, and decimals counted in tens or thousands came out mislabelled.

**This computer has faulty memory.** It flips a single bit now and then, which we've caught in plain C programs too. So if one check fails and then passes on the same files, the hardware is the likely cause. `verify` now says whether memory, the file or the check itself was at fault.

## Running it

It's all one program, `bench`, written in Blood. It doesn't use Slab's library. Programs and libraries that aren't ours say what's in a file.

```sh
blood build bench.main -o /tmp/bench       # in Slab's own folder
/tmp/bench build                           # Slab, and Rerun's and MCAP's own code
/tmp/bench fetch                           # the recordings, about 1 GB
/tmp/bench prepare
/tmp/bench check                           # says which checks there are
/tmp/bench check referee                   # runs one of them on those recordings
/tmp/bench check all                       # runs all but the longest
```

To choose the files yourself, put them after the name. `bench check NAME -` says how. It exits with 1 if anything is wrong, and then leaves its files in `compare/out/work`.

**Two checks find something in the build of 27 December 2026:**

- `rrd-killed`: an import or export that's killed while it syncs the new file can leave an `out.NUMBER.part` file behind. The file that was there before is never harmed.
- `pipes`: a finished file has its index twice. If one of the two is damaged, `filter`, `combine`, `split` and `tidy` still copy every row and mark the copy as incomplete, but they don't say so.

| `bench check` | What it checks |
|---|---|
| `same` | Every value against Rerun's reader |
| `referee` | Answers against Rerun's query engine |
| `tables` | Tables against Rerun's query engine |
| `clips` | Keyframes and video clips. `ffmpeg` decodes some of them |
| `rrd-back` | `.rrd` files there and back |
| `mcap-back` | `.rrd` files to MCAP and back |
| `messages` | MCAP files there and back, broken ones too |
| `odd` | Rare and broken `.rrd` files, there and back |
| `tools` | Splitting, filtering and combining, against Rerun's own tools |
| `parquet`, `shapes` | Parquet files from recordings and from random tables, read by two libraries that aren't ours |
| `readings` | Made-up odd readings: to MCAP and back, and to Parquet |
| `damage`, `cut` | Damaged and cut-off files |
| `crash` | Kills and simulated power cuts while recording |
| `killed`, `rrd-killed`, `tools-killed` | What's left when an export, an `.rrd` import or a tool is killed, or the disk is full |
| `pipes` | Every command with `-`: broken input, full disks, and being killed |
| `mutants` | Breaks `compare` and the pipes on purpose, to see if the tests notice. Not part of `all` |

**To time a change to Slab,** use these. For `encode` and `record`, `--against old=/tmp/slab-old` puts an older build next to the new one:

| Command | What it times |
|---|---|
| `bench race` | Size and reading, for any `.rrd`, against `.rrd` and MCAP |
| `bench encode` | How fast recordings are packed, against Rerun's Rust code |
| `bench record` | How fast a flight log is recorded, against Rerun's Rust and C++ libraries |
| `bench speed` | `slab compare` and pipes against `rerun rrd`, for time and memory |

`bench run` and the rest make [the page's numbers](../site/bench/README.md). `bench make` makes files to test with: a big recording, one with a late change, awkward ones, and long MCAPs. `bench` alone lists everything.

**What's in the folders:**

- `src/` is `bench`.
- `native/` is the Rust program that times Rerun's own code and MCAP, and tells the checks what's in a file. The notes at the top of `main.rs` list its commands.
- `cpp/` has small programs that use C++ libraries: Rerun's and MCAP's for recording, MCAP's for reading, and Arrow's for Parquet.

**You need** what [the page's numbers](../site/bench/README.md) need. The checks also use `bwrap`, `script`, `taskset` and `prlimit`, which most Linux systems have. Without `cmake`, only one library reads the Parquet files. Rerun's command line turns on anonymous analytics the first time it runs. `rerun analytics disable` turns it off.

**Data:** `bench fetch` downloads [Nominal's quadrotor log](https://huggingface.co/datasets/nominal-io/px4-ulog-quadrotor), [PX4's sample log](https://github.com/PX4/pyulog/tree/main/test) and the page's other recordings. The results above also used more of Rerun's example recordings and public MCAP samples.
