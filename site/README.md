# The Slab page

One page that explains how Slab differs from Rerun's `.rrd`, and compares both with MCAP on seven real recordings. Plain HTML, CSS and JavaScript. Nothing to build, and it loads nothing from other sites.

**Look at it:** `python3 -m http.server 8091 --bind 127.0.0.1 --directory site`, then open <http://127.0.0.1:8091>. The live simulation uses the graphics card only on `localhost` or over HTTPS. Anywhere else it draws with the processor.

| Folder | What's in it |
|---|---|
| `index.html` | All the words |
| `look/` | `dots.js` draws dots, `blood.js` the dripping name, `demos.js` the four things to poke at, `bars.js` and `bench.js` the charts |
| `data/` | What was measured. The page draws from these files, and `bench/` makes them |
| `bench/` | How it was measured, and [how to repeat it](bench/README.md) |
| `relay/` | relay 5, built with `./build.sh web FOLDER` in Autopsy's `experiments/arcade`. Its files belong together, so replace all of them at once |
| `fonts/` | Departure Mono, IBM Plex Mono and Anton, with their licences (all OFL) |
| `check/` | `chrome.mjs` takes pictures of the page in a Chrome without a window |

**On the web:** [page.yml](../.github/workflows/page.yml) puts it on GitHub Pages, at <https://anveld-dev.github.io/slab/>, whenever `site/` changes on `main`. `bench/` and `check/` stay out of it.

**Before it goes public:**

- The nuScenes recording is licensed for non-commercial use. The page has numbers from it and no pictures. Keep it that way.
- The numbers are from the day named in [how we measured](bench/README.md#how-we-measured). Measure again after changes to the format.
