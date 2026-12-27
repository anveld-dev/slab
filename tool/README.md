# What the `slab` program does

Getting data in and out, the tools for recordings, and reading from cloud storage. The commands themselves are in [the main README](../README.md#commands).

## In and out

**What gets lost on the way out:**

- **Parquet has no place for** Rerun's screen layouts, or message definitions. You're told if there were any.
- **An MCAP doesn't say which messages are whose** if they're from several recordings, and leaves out definitions that nothing uses. You're told about both.
- **An `.rrd` field that's always an empty vector** forgets what kind of number it would have held.
- **An MCAP with only attachments or metadata** has no place to say that the recording is incomplete. You're told.
- **Pictures and point clouds from MCAP** become plain fields in an `.rrd`. Rerun will plot them but won't show them as pictures.

**Memory:** every import and export works through the file a piece at a time, also if the recording was never finished. With files of 2 to 5.5 GB, none took more than 262 MB. The nuScenes MCAP takes about 350 MB to import.

**`.rrd` import against `rerun rrd merge`,** the closest thing Rerun has: ours takes 2.5 s and 157 MB for a 2 GB file, and Rerun takes 3.2 s and 2,107 MB. Rerun is still quicker on a 14 MB file full of pictures (114 against 151 ms), and uses a bit less memory on two of the files.

**An export never harms what was there.** A new file has no name until it's whole, and then it takes the old one's place in one step. So if the export is killed, nothing is left behind, unless that's in the very short time between naming it and moving it into place. Then there's a `NAME.<random>.part` file. A folder can't be without a name: a killed Parquet export leaves `NAME.<random>.part`, and the next export to the same place deletes it. That's also what's left of a file on a disk that can't do this, or with more than 256 files at once. A Parquet folder is only replaced if everything in it is from an earlier export.

**MCAP import** over 64 MB works in pieces too. While it does, it needs free disk space for up to twice the result, and so does tidying or repairing a big recording. The old file is never touched until the new one is whole.

**A damaged MCAP** is still imported as far as possible. What's saved is marked incomplete, and so is every copy made of it later. `slab check` tells you.

| The MCAP | Exit code |
|---|---|
| Is fine | 0 |
| Was cut short, as after a crash | 0, with a warning |
| Is damaged, or doesn't match its own check value | **1, but what could be saved is there** |
| Has all of its data, but its index or its end is missing | 0, with a warning, and it isn't marked |

**Refused on purpose,** with a reason: `.rrd` files from before Rerun 0.24 (run `rerun rrd migrate` first), and four rare Arrow layouts (list views, run-end encoding, zero-size binary, and Arrow's own compression).

## The four tools

- **`split`** cuts at given times, or into equal parts. Each part also gets what was already true when it starts, and video from the last keyframe.
- **`filter`** keeps or drops paths, fields, clocks, recordings or a stretch of time.
- **`combine`** joins files. The same recording becomes one again, also from pieces that overlap, and every row is in it as often as it was recorded.
- **`compare`** says whether two recordings hold the same data, and where they start to differ. How the rows are packed doesn't count. It ends with 0 for the same, 1 for different and 2 if something went wrong, so scripts can use it.

The first three beat Rerun's `split`, `filter` and `merge` on time and memory in all 28 races, on 7 recordings. `compare` is 4.7 to 18.4 times faster than Rerun's on the same 7:

| | Rerun | Ours |
|---|---|---|
| Split into 4 (`abc`) | 340 ms, 320 MB | **201 ms, 183 MB** |
| Drop a clock (`hiw`) | 219 ms, 168 MB | **72 ms, 42 MB** |
| Combine 4 parts (`hiw`) | 587 ms, 304 MB | **104 ms, 84 MB** |
| The closest: split `libero` | 119 ms, 130 MB | **85 ms, 75 MB** |
| Compare two equal files of 1.45 GB | 2,779 ms, 3,337 MB | **108 ms, 13 MB** |

**A finished recording has its index twice,** at the start and at the end. If one is damaged, `split`, `filter`, `combine`, `tidy` and `repair` use the other. They tell you, and mark the copy as incomplete, because nothing vouches for the whole file anymore.

## Pipes

`-` stands for standard input or output, so commands can be chained. What comes in is kept in a nameless file in `TMPDIR` until the command ends. Filtering and merging this way is 1.6 to 4.6 times faster than with Rerun's tools. An unfinished recording is refused from a pipe, except by `check` and `repair`, because it looks just like one whose sender failed halfway.

## Unfinished recordings

They come from a crash, for example. They work everywhere a finished one does, and nothing loads them whole. For one of 2.3 GB:

| | Before | Now |
|---|---|---|
| Open | 3,139 ms, 4,098 MB | **4.6 ms, 12 MB** |
| `check` every byte | 3,360 ms, 4,098 MB | **884 ms, 157 MB** |
| `repair` | 15.8 s, 5,278 MB | **13.9 s, 289 MB** |

Rerun's Rust code has to read a whole `.rrd` of that size to know the same about it, which takes 1,977 ms.

## From cloud storage

`info`, `ask`, `table` and `clips` take an `https://` address wherever they take a file, and only download the parts they need. So does `slab.Part.open`. If you know which paths you'll ask about, `slab.Part.open_for` is quicker.

```sh
slab info https://BUCKET.s3.amazonaws.com/run.slab
slab info "$(aws s3 presign s3://BUCKET/run.slab)"     # a private file
```

We got the same bytes as `curl` from Amazon S3, Google Cloud Storage, Hugging Face and GitHub releases. With seven recordings and seven videos on a server of our own, all 42 answers were the same from disk, over HTTP and over HTTPS.

| One thread, server on this computer | HTTP | HTTPS |
|---|---|---|
| Speed | about 850 MB/s | about 700 MB/s |
| Opening a file | 1.4 ms | 2.8 ms |

Over a real network, opening takes one more round trip than plain HTTP.

- **Don't trust it with secrets yet.** The TLS is Blood's own `tls` package. Its authors call it an early, unaudited version that isn't for production.
- **It checks who it's talking to,** with the system's certificates, or the ones in `SSL_CERT_FILE`. An expired certificate, a wrong name or an unknown signer is refused. There's no way to turn that off.
- **Only TLS 1.3.** The big storage services have it. An older server gets a clear error.
- **Redirects work,** up to 10. One from HTTPS to plain HTTP is refused. If a link runs out halfway, it goes back to the first address for a new one.
- **No proxies, and no S3 keys.**
- **Tools that go through the whole file,** such as `check`, `filter`, `split` and `compare`, need it downloaded first.
