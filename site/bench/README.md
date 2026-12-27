# How to repeat the numbers on the page

Every script starts with a note on how to run it. This is the order.

## What you need

- **`SLAB`**: `blood build slab.tool.main -o slab`. The page used the Slab of 26 December 2026.
- **`RERUN_NATIVE`**: `cargo build --release` in `compare/native`. It has Rerun 0.47.0's own crates and the `mcap` crate 0.26.0.
- **`MCAP_CPP`**: `compare/cpp/mcap.cpp`, which records with MCAP's C++ library 2.2.0. The top of the file says how to build it.
- **Python** with `rerun-sdk` 0.47.0, `mcap`, `numpy`, `pandas`, `pyarrow`, `lz4`, `zstandard`, `xxhash` and `crc32c`.
- **Linux** with `strace`. The checks on the page also need Node and Google Chrome.

## The recordings

`RECORDINGS` is a folder with a folder for each of them. The names are at the top of `time.py`, and the page's credits say where they come from.

| File | What it is | How it's made |
|---|---|---|
| `a.rrd` | As recorded | `compare/mkrrd.py` for the two flight logs. The others come as an `.rrd` |
| `b.rrd` | Optimized | `rerun rrd optimize a.rrd -o b.rrd` |
| `i.slab`, `s.slab` | As recorded, and tidied | `slab import a.rrd i.slab`, then `slab tidy i.slab s.slab` |
| `z.mcap`, `l.mcap`, `n.mcap` | Zstd, LZ4, uncompressed | `RERUN_NATIVE others make a.rrd CLOCK z.mcap l.mcap n.mcap`. The first letter picks which |
| `mo.txt` | 1,000 single values to ask for | A line has an app, a recording, a path, a field, a clock and a time, with tabs between |
| `t0.txt`, `t1.txt`, `t2.txt` | Three tables: every moment, gaps filled, and up to 1,000 moments | `prepare` in `compare/race.py` makes ones like these |

**`b.rrd` has the default settings of `optimize`.** We also tried the `live` profile, a split ratio of 1, that with chunks of 128 KB, and chunks of 16 MB. A split ratio of 1 made single values up to 6.8x faster to read and tables up to 2.4x, but the flight logs grew to over four times their size and one field took four times as long. Slab stayed ahead in every size, field, whole file, single value and table. That was two rounds, one for tables, on a busy computer, so it isn't in `results.json`.

`v/NAME` has the videos, with `b.rrd`, `s.slab`, the MCAP files and `q.txt`: 1,000 jumps, with an app, a recording, a path, a clock and a time on each line. `quad.bin` is the flight log that gets recorded, from `compare/export.py`.

**The question files aren't in the repository,** and neither is the script that picked them at random. With your own, the numbers will be a little different.

`RERUN_NATIVE others check` compares every value in an MCAP with its `.rrd`, and `compare/same.py` does it for Slab.

## The benchmarks

Put it all in memory first (`/dev/shm`), except the folder for the `log` part: that one should be on a disk.

```sh
for k in 1 2 3 4 5 6 7; do for w in log video tables files; do
  python3 time.py SLAB RERUN_NATIVE MCAP_CPP RECORDINGS WORK t_${w}_$k.json $w 1
done; done
python3 sum.py t_*.json ../data/results.json      # best, middle and worst round, and who won. Prints every draw
python3 onpage.py t_*.json                        # checks the page and results.json against the rounds
```

The page used 14 rounds of `log`, because the disk was busy, and 7 of the others. A round takes 4 or 5 minutes. Don't run anything else at the same time if you can help it.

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

**Every number is in [`data/results.json`](../data/results.json):** the best, middle and worst round of each, and under `against`, who won and by how much. Sizes are in bytes. `slab` is the size after `slab tidy`, and `slab as recorded` the one before.

## The demos

| Script | What it finds | On the page |
|---|---|---|
| `reads.py` (questions in `questions.py`), then `layout.py` | Which bytes a question reads, and what's where in the file | ask for one thing |
| `columns.py` | What one column costs in each file | pack a column |
| `flips.py`, then `verify.py` | What the readers say after one flipped bit, and whether `rerun rrd verify` notices | break one bit |
| `growmcap.py`, then `unfinished.py` | How much of an unfinished file has to be read | pull the plug |
| `demo.py` | Puts all but `columns.py` together, as `data/demo.json` | |

`rrd.py`, `slabfile.py` and `walk.py` take the files apart for the others. They don't use any of our Blood code, so they also check that the files are what we say they are.
