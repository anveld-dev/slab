# The Slab page

One page that explains how Slab differs from Rerun's `.rrd`, and compares both with MCAP on seven real recordings. Plain HTML, CSS and JavaScript. Nothing to build, and it loads nothing from other sites.

**Look at it:** put any web server on this folder, such as `npx http-server site -a 127.0.0.1 -p 8091`, and open <http://127.0.0.1:8091>. The live simulation uses the graphics card only on `localhost` or over HTTPS. Anywhere else it draws with the processor.

| Folder | What's in it |
|---|---|
| `index.html` | All the words |
| `look/` | `dots.js` draws dots, `demos.js` the four things to poke at, `bars.js` and `bench.js` the charts |
| `data/` | What was measured. The page draws from these files, and [`bench`](bench/README.md) makes them |
| `bench/` | [How it was measured, and how to repeat it](bench/README.md) |
| `relay/` | relay 5, built with `./build.sh web FOLDER` in Autopsy's `experiments/arcade`. Its files belong together, so replace all of them at once. The arrows next to the machine's name are drawn in the picture (`title` in `web/game.blood`), and `show.js` puts a button on each, so both have to agree on where they are |
| `fonts/` | Departure Mono and IBM Plex Mono, with their licences (all OFL) |
| `check/` | `chrome.mjs` takes pictures of the page in a Chrome without a window |

**On the web:** [page.yml](../.github/workflows/page.yml) puts it on GitHub Pages, at <https://anveld-dev.github.io/slab/>, whenever `site/` changes on `main`. `bench/` and `check/` stay out of it.

**The look** is a game for the first Macs: ink on paper, in whole dots, with the name cut from stone. What would be another color is another pattern or kind of dot. Blue is the only accent and is used in few places: Slab in the charts, the bytes a reader fetches, and the gates in the simulation. Everything else stays black and white.

**The picture in link previews** is `look/card-bit.png`, 1200 by 630. The tags in `index.html` have the site's full address in them, so change those if it moves. X and others keep a picture for days, so a new one needs a new file name.

**Before it goes public:**

- The nuScenes recording is licensed for non-commercial use. The page has numbers from it and no pictures. Keep it that way.
- The numbers are from the day named in [how we measured](bench/README.md#how-we-measured). Measure again after changes to the format.
