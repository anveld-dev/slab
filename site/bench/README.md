# How to repeat the numbers on the page

One program makes everything: `bench`, in [`compare/`](../../compare/README.md). It's written in Blood and uses none of Slab's own code. It runs the finished programs: Slab, Rerun's Rust and C++ libraries, and MCAP's.

```sh
blood build bench.main -o /tmp/bench       # in Slab's own folder
/tmp/bench all                             # builds, downloads, prepares, times, and checks the page
/tmp/bench publish                         # puts the new numbers in site/data
```

Those are the steps of `all`, and each can run alone:

| Command | What it does |
|---|---|
| `bench build` | Builds Slab and our Rust and C++ code, and downloads Rerun's command line and the C++ libraries |
| `bench fetch` | Downloads the seven recordings and six test videos |
| `bench prepare` | Turns each into the files below, and picks what to ask them |
| `bench run` | Times everything: 7 rounds of `log`, `video`, `tables` and `files`. A round takes 4 or 5 minutes |
| `bench report` | Puts the rounds together, says who won, and makes `results.json` |
| `bench demos` | Makes `demo.json` and `columns.json` for [the demos](#the-demos) |
| `bench page` | Opens a copy of the page in Chrome with the new files, and compares every number on it with the rounds |

**Use a quiet computer.** `bench run` looks for a second first, and stops if other programs keep more than one core busy (`--busy` goes on anyway). The report says how busy it was, and which numbers were unsteady. `bench run log --more --rounds 7` adds rounds to one part.

Everything goes in `compare/out`, or in another folder with `bench --home FOLDER`. While timing, the recordings are copied to memory (`/dev/shm`), about 3 GB. Only what gets recorded goes to a disk.

**You need** Linux, Blood, Rust, a C++ compiler, `git`, `curl` and `strace`. The page's check needs Node and Google Chrome. `cmake` is for two extra programs: Rerun's C++ recorder and Arrow's C++ Parquet reader. Without it they're left out.

## The recordings

In `compare/out/data` there's a folder for each. The page's credits say where they come from.

| File | What it is |
|---|---|
| `a.rrd` | As recorded. For the two flight logs, `bench` writes it from the `.ulg` file with Rerun's own library |
| `b.rrd` | After `rerun rrd optimize` |
| `i.slab`, `s.slab` | As imported, and after `slab tidy` |
| `z.mcap`, `l.mcap`, `n.mcap` | With Zstd, with LZ4, and uncompressed |
| `mo.txt` | 1,000 single values to ask for: random fields, each at a random time after its first value |
| `t0.txt`, `t1.txt`, `t2.txt` | Three tables: every moment, gaps filled, and up to 1,000 moments from when half the fields have a value |

**`b.rrd` has the default settings of `optimize`.** We also tried the `live` profile, a split ratio of 1, that with chunks of 128 KB, and chunks of 16 MB. A split ratio of 1 made single values up to 6.8x faster to read and tables up to 2.4x, but the flight logs grew to over four times their size and one field took four times as long. Slab stayed ahead in every size, field, whole file, single value and table. That was two rounds, one for tables, on a busy computer, so it isn't in `results.json`.

`v/NAME` has the videos, with `q.txt`: 1,000 jumps to random frames. `quad.bin` is the flight log that gets recorded.

**The published numbers used other questions.** The script that picked them is lost. `bench prepare` picks its own, the same ones every time, so your numbers will be a little different.

`rerun-native others check` compares every value in an MCAP with its `.rrd`, and `bench check same` does it for Slab.

## How we measured

- **Hardware:** AMD Ryzen 9 5900XT, 16 cores, 96 GB of DDR4-3200 RAM, Ubuntu 24.04. Read tests used files in memory (tmpfs). We recorded to an NVMe disk.
- **Versions:** Rerun's Rust crates 0.47.0, the `mcap` crate 0.26.0, MCAP's C++ library 2.2.0 and Slab as it was on 26 December 2026.
- **Timing:** in each round, the formats took turns on the same task. Each timing is the median of up to 7 runs. For single values and video jumps, it's the median of 1,000 queries.
- **A busy computer:** other jobs ran throughout, often more than the cores could handle. We show each format's best round because we assume other jobs can only slow it down. A win has to hold in the middle round too. Otherwise it's a draw, as are times within 10% of each other. File sizes are exact and only tie if equal.
- **Checks:** we compared every value across formats. We also stop timing if counts of answers, rows or frames differ.
- **Three tables:** two use every timestamp from 5 sources. One uses up to 1,000 timestamps from 12.
- **Reading `.rrd`:** Rerun's Rust code read the files. Each bar shows the better file, before or after `rerun rrd optimize`. Video jumps are only timed on the optimized file, because it marks keyframes.
- **Reading MCAP:** the `mcap` crate wrote the files and loads their index. Our own Rust code does the rest. When we read whole files, that was faster than MCAP's Rust or C++ library in most tests.
- **Recording `.rrd`:** Rerun's library collects rows and writes them on its own threads at least five times a second. For single rows, we tried logging each field separately and the whole row as a list. Each bar shows the better result.
- **Recording MCAP:** we tried the official C++ and Rust libraries. Each bar shows the better result. Both used one thread and wrote each 1 MB chunk when it was full. There's no batch mode, so we sent 1,000 messages per batch.
- **Recording Slab:** single rows use one thread, which writes once it has 4,096 rows from one sensor. In batch mode, a second thread writes.
- **Unfinished files:** we cut the Slab file at 47 points and measured each one. We cut the `.rrd` and the MCAP at three points each. Both read everything every time, so we drew their lines through those.

What's unfair:

- **To `.rrd`:** Rerun returns a finished Arrow table. Our Slab and MCAP code returns values and their row numbers. In an earlier test, building the full tables doubled Slab's time.
- **To MCAP:** it's built to preserve incoming messages byte for byte. We started with `.rrd` files. MCAP can only search by one clock, so that's the one we used.
- **To Slab:** it checks everything it reads for damage. An `.rrd` has no data checksums. MCAP checks whole chunks when it reads them, but skips the check for single values.
- **To `.rrd` and Slab:** for MCAP, "everything" stops at whole messages. The other times include unpacking fields. We also omit Rerun's row IDs from MCAP and pack messages as tightly as we can. ROS or Protobuf messages would be bigger.
- **All of it:** we built Slab and chose the tests.

**This is about the published numbers.** They're from before `bench`, which leaves out MCAP's Rust recorder. C++ recorded more rows a second in every test and used less memory. Rust only won at the slowest 1% of batch calls, which the page doesn't show. After measuring again, update this section too.

**Every number is in [`data/results.json`](../data/results.json):** the best, middle and worst round of each, and under `against`, who won and by how much. Sizes are in bytes. `slab` is the size after `slab tidy`, and `slab as recorded` the one before.

## The demos

`bench demos` runs all of these. Each also runs alone.

| Command | What it finds | On the page |
|---|---|---|
| `demo-reads`, then `demo-layout` | Which bytes a question reads, and what's where in the file | ask for one thing |
| `demo-columns` | What one column costs in each file | pack a column |
| `demo-flips` | What the readers say after one flipped bit, and whether `rerun rrd verify` notices | break one bit |
| `demo-unfinished` | How much of an unfinished file has to be read | pull the plug |

They take the files apart by themselves, without any of Slab's own code. So they also check that the files are what we say they are.

The published `demo.json` and `columns.json` are from before `bench`, and used Rerun's and MCAP's Python readers for the last two. `bench` uses their Rust and C++ readers.
