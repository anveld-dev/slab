# Slab: a better `.rrd`

_A prototype in [Blood](https://blood-lang.org): about 29,900 lines, plus 11,000 of tests. The format can still change at any time, so don't keep anything important in it. Rerun figures are for version 0.47.0._

**Slab** is a recording format for robots, made for Autopsy, which shows and checks recordings. Its files end in `.slab`, and the program that works with them is `slab`. Older notes call them `aufmt` and `.aut`. Files made before the new name can't be opened any more, so import those again.

**The goal:** store everything `.rrd` can, answer the same questions, then beat it on size, speed and safety.

**Where we are:** it holds everything in seven real `.rrd` files, value for value, and [gives the same answers](compare/README.md#same-data-same-answers) as Rerun's own query engine. It beats `.rrd` in 86 of our 89 newest comparisons and draws the other 3. Recordings can also go back out as `.rrd`, MCAP and Parquet.

**Where we fall short:**

- **Private cloud storage.** Public files and signed links work over HTTPS. We can't log in with S3 keys, and [nobody has audited our TLS](tool/README.md#from-cloud-storage).
- **Parquet was quicker** at one field, one value and video when we last timed it, on 24 December 2026.
- **Tools.** Rerun has a viewer, SQL and libraries for other languages. We have [none of those yet](#still-missing).

## At a glance

| | `.rrd` | MCAP, Zstd | Slab |
|---|---|---|---|
| Size of all 7 recordings | 356 MB | 331 MB | **326 MB** |
| One field, all 7 | 26.8 ms | 103 ms | **3.1 ms** |
| Everything, all 7 | 147 ms | 190 ms | **83 ms** |
| One value at a moment, typical | 125 µs | 178 µs | **10 µs** |
| Video jump, typical | 311 µs | 251 µs | **123 µs** |
| 21 tables | 5,250 ms | 566 ms | **104 ms** |
| Recording row by row, rows a second | 0.57M | 1.73M | **3.58M** |
| Recording in batches, rows a second | 2.13M | 2.77M | **12.4M** |

Lower is better, except for rows a second. The first four rows and the tables are over 7 recordings, and the jumps over 7 videos: totals for whole files, fields and tables, averages for the rest. `.rrd` gets the better of the original file and the one `rerun rrd optimize` makes. When recording, everyone hands their rows to the OS. Uncompressed MCAP is quicker at some of this, but its files are 1.2 to 8.5 times the size of Slab's.

These are the page's numbers, from 26 December 2026: [all of them](site/data/results.json), and [how we measured](site/bench/README.md#how-we-measured).

## What it stores

The data model is Rerun's:

- **Chunks:** a run of rows for one path, with columns for its fields
- **Several clocks per row**, or none, for data that's true the whole time
- **Row IDs**, so ties have a clear winner
- **Nested values:** lists, fixed-size vectors, structs and unions, up to 16 deep
- **Video**, with its keyframes marked
- **Several recordings per file**, plus saved screen layouts
- **Rerun's own names** for each field, such as its type and what it's part of

On top of that, it has **messages** (ROS 2, ROS 1 and Protobuf, as fields and still byte for byte).

What we do differently on disk:

| | `.rrd` | Ours |
|---|---|---|
| Layout | An Arrow table per chunk | Each column on its own, so one field can be read alone |
| Compression | LZ4 for the whole chunk, if it saves 10% | The best of several number encodings per column, plus LZ4 or Zstd |
| Checksums | Index only | Every part, down to 16 KB pieces |
| Index | At the end, if the file closed properly | Saved in parts while recording. A finished file has one for each channel at the front, so a question only reads the ones it needs, and a spare at the end. |
| Smallest and largest values | Clocks only | Every number column |

## Getting data in and out

| | In | Out |
|---|---|---|
| **`.rrd`** | Every value the same, in all 7 files. Rerun 0.24 or newer. | Every value the same again. `rerun rrd verify` passes. |
| **MCAP** | Faster than Rerun's converter, with less memory | Every message, attachment and note comes back unchanged. Everything else goes in as JSON, and our import turns it back. |
| **Parquet** | — | One file for each path. Arrow's C++ library and the `parquet` crate read every value right. |

[What gets lost on the way, how much memory it takes, and what's refused](tool/README.md#in-and-out).

## Tools

- **`split`, `filter`, `combine` and `compare`** work on recordings without unpacking more than they need. [Timings against Rerun's](tool/README.md#the-four-tools).
- **Commands can be chained,** with `-` for [standard input or output](tool/README.md#pipes).
- **[Unfinished recordings](tool/README.md#unfinished-recordings),** such as after a crash, work everywhere a finished one does.
- **`info`, `ask`, `table` and `clips`** take an [`https://` address](tool/README.md#from-cloud-storage) too, and only download the parts they need.

## Damage and crashes

**Slab has never returned a wrong value** from a damaged file in any of our tests, and a full check noticed every flipped bit. Reading a damaged `.rrd` often gives wrong values without an error. Kills and simulated power cuts lost nothing that had been reported as saved. [What we tried](compare/README.md#damage-and-crashes).

## Still missing

Compared with `.rrd` and Rerun's tools:

- **Logging in to cloud storage** with keys. Signed links work.
- **A viewer**
- **Libraries for Python, C++ and Rust**, and SQL
- **Watching a recording from another program**
- **Tables and "latest value" on live data.** Those only work on files so far.
- **Adding a channel while recording**
- **Video stored as a file** (`AssetVideo`), and references to its frames. The data is kept, but we don't look inside.
- **Several rows for one moment in a table.** Rerun has this in its source, but not in its Python library.
- **Upgrading old screen layouts** to Rerun's newest version

**JSON messages** are kept whole, so their fields can't be searched. If two files have clocks with the same name but different units, we mix them without a warning.

**A block is always read whole,** so the biggest one decides how much memory a job needs. Opening an unfinished recording over the web takes a request for each part of its index, about 130 for 2 GB.

**Not tested:** real power cuts, recordings that last hours, slower disks, and any computer besides this one.

## What's where

| Folder | What's in it |
|---|---|
| `src/` | The library, `slab`, with its tests. Autopsy builds on this |
| `tool/` | The `slab` program, and [what it does](tool/README.md) |
| `compare/` | [`bench`](compare/README.md), which checks Slab against Rerun, MCAP and Parquet, times them, and makes the page's numbers |
| `site/` | [The page](site/README.md) that explains Slab next to `.rrd` and MCAP, with the newest timings |

To build on it, add this to a `package.blood` and run `blood pkg lock`, which pins the newest commit:

```blood
deps: [Dep { name: "slab", source: .Git { url: "https://github.com/anveld-dev/slab.git", branch: "main" }, caps: [.Clock, .Env, .Fs, .Net, .Random, .Scheduler, .Stdio], allow_ffi: true }]
grants: [Grant { via: ["slab", "tls"], caps: [.Fs] }]
```

## Run it

```sh
blood pkg fetch                                # once, for Blood's own `tls`
blood test --release
blood build slab.tool.main -o /tmp/slab
/tmp/slab import FILE.rrd OUT                  # convert a Rerun recording
/tmp/slab mcap-import FILE.mcap OUT            # or an MCAP
/tmp/slab export FILE... OUT.rrd               # and back
/tmp/slab mcap-export FILE... OUT.mcap
/tmp/slab parquet FILE... FOLDER               # one Parquet file for each path
/tmp/slab info OUT                             # what's in it
/tmp/slab info https://HOST/FILE.slab          # the same, without downloading it all
/tmp/slab check OUT                            # verify every byte
/tmp/slab compare OUT OTHER                    # do they hold the same data?
/tmp/slab import - - < FILE.rrd | /tmp/slab filter - --keep /camera -o OUT    # `-` is standard input or output
/tmp/slab tidy OUT SMALLER [remark]            # merge small chunks, and redo keyframe marks
/tmp/slab split OUT -o FOLDER --parts 4        # cut it up; --help after any of these four says how
/tmp/slab filter OUT -o NEW --keep /arm        # only some paths, fields, clocks or times
/tmp/slab combine FILE... -o NEW               # join files, with repeats going in once
/tmp/slab table QUESTIONS ANSWERS OUT...       # many fields at once; compare/src/answers_tables.blood shows the format
/tmp/slab clips QUESTIONS ANSWERS OUT...       # video for a moment; compare/src/answers_clips.blood shows the format
/tmp/slab record LOG.bin OUT 60 1 64 100       # live test: seconds, speed, memory in MB, sync every ms
```

## License

[MIT](LICENSE). The page's fonts have [their own](site/fonts).
