// The four things to poke at. All of them show real files, measured by the scripts in ../bench.
import { Field, when, calm, BAYER, BG, FAINT, DIM, MID, INK, DARK, RED, HOT, PALE, PAL } from './dots.js'
import { el, tabs, hold, bars, parts, size, count } from './bars.js'
const $ = (q, e = document) => e.querySelector(q), $$ = (q, e = document) => [...e.querySelectorAll(q)]
const words = (head, text) => [el('b', {}, ...[head].flat()), el('span', {}, ...[text].flat())], say = (box, head, text) => ($('.say .now', box) ?? $('.say', box)).replaceChildren(...words(head, text))
const dot = (c, s, whole = 7) => { const k = el('canvas', { width: whole, height: whole, style: 'width:14px;height:14px;image-rendering:pixelated' }), x = k.getContext('2d'), n = Math.max(1, Math.round(whole * s)); x.fillStyle = PAL[c]; x.fillRect(whole - n >> 1, whole - n >> 1, n, n); return k }
const dots = (ul, list) => ul.replaceChildren(...list.map(([c, s, t]) => el('li', {}, dot(c, s), t)))

// --- ask for one thing
const LOOK = { c: [DIM, .5], l: [MID, .5], n: [INK, .72], i: [PALE, 1], o: [FAINT, .5] }, KIND = { c: 'camera', l: 'lidar and radar', n: 'numbers and small items', i: 'index' }
const ASK = [
  ['frame', 'video frame', 'Three cameras film two arms setting up chess pieces. Get one camera’s frame at 31 seconds.', 'Both readers need 166 frames, back to the last full picture. Slab reads just those. The .rrd reader gets the whole group (a chunk). Over 100 random jumps, .rrd averaged 2.97 MB and Slab 1.46 MB.'],
  ['photo', 'photo', 'A robot sweeps the floor. Its cameras save individual JPEGs. Get one photo.', 'The .rrd reader fetches a whole chunk of photos at once. Slab reads and checks 16 KB at a time, so you can skip the other photos.'],
  ['sweep', 'lidar sweep', 'A car has six cameras, five radars and a lidar. Get the points from one full turn of the lidar.', 'Each sweep already has its own chunk in the .rrd, so the gap is small. Slab compresses the points more and skips colors and other fields you didn’t ask for.'],
  ['gyro', 'gyroscope', 'Read one axis of a drone’s gyroscope for the whole flight, from start to landing.', 'This log has many fields in one table. The .rrd packs them together, so you have to read them all. Slab packs each field separately.'],
  ['joint', 'joint angles', 'Back to the two arms. Get the right arm’s joint angles for all 100 seconds of the recording.', 'Rerun already gives those angles their own chunk. There’s almost nothing to skip.'],
]
function ask(box, reads) {
  const COLS = 60, field = {}
  for (const f of $$('figure', box)) field[f.dataset.who] = new Field($(':scope > canvas', f), COLS, 61)
  const result = q => { const r = reads[q].rrd.answered / reads[q].slab.answered; return r > 1.12 ? ['.rrd reads ', el('mark', {}, `${r.toFixed(r < 3 ? 1 : 0)}x`), ' what Slab does.'] : 'almost a tie.' }
  const about = hold($('.about', box), ASK.map(a => a[2])); hold($('.say', box), ASK.map(a => words(result(a[0]), a[3])))
  let shown = false, now
  const tell = q => {
    const row = ASK.find(a => a[0] === q), kinds = new Set(Object.values(reads[q]).flatMap(it => [...(it?.dots ?? '').matchAll(/[a-z]/g)].map(m => m[0])))
    for (const f of $$('figure', box)) { const it = reads[q][f.dataset.who]; $('.size', f).textContent = size(it.size); $('.big', f).replaceChildren(`reads ${size(it.answered)}`, el('small', {}, `+ ${size(it.opened)} to open`)); $(':scope > canvas', f).setAttribute('aria-label', `Dots show a ${size(it.size)} file. The reader fetches ${size(it.answered)} for the answer.`) }
    // Kinds that aren't in this recording keep their place, or the text below would move
    const kind = k => [...LOOK[k], KIND[k]], all = [...'cln'], here = all.filter(k => kinds.has(k)), gone = all.filter(k => !kinds.has(k))
    dots($('.key', box), [[RED, 1, 'for the answer'], [HOT, 1, 'to open the file'], ...here.map(kind), ...gone.map(kind)]); [...$('.key', box).children].slice(2 + here.length).forEach(li => li.style.visibility = 'hidden')
    $('.key', box).children[1 + here.length].after(el('li', {}, `${size(reads[q].per)} per dot`)); about.textContent = row[2]; say(box, result(q), row[3])
  }
  const draw = q => {
    for (const f of $$('figure', box)) {
      const who = f.dataset.who, it = reads[q][who], per = reads[q].per, F = field[who], color = new Uint8Array(F.n), big = new Float32Array(F.n).fill(1); let i = 0
      for (const [, k, n] of it.dots.matchAll(/([a-z])(\d+)/g)) { for (let e = Math.min(F.n, i + +n); i < e; i++) { color[i] = LOOK[k][0]; big[i] = LOOK[k][1] } }
      const mark = (list, c) => { for (const [at, n] of list) for (let d = Math.floor(at / per); d <= Math.floor((at + n - 1) / per) && d < F.n; d++) { color[d] = c; big[d] = 1 } }
      mark(it.open, HOT); mark(it.answer, RED); F.to(color, big, 520)
    }
  }
  for (const v of Object.values(reads)) v.per = v.per ?? v.rrd.per
  tabs($('.tabs', box), ASK.map(a => [a[0], a[1]]), q => { now = q; tell(q); if (shown) draw(q) }); when(box, () => { shown = true; draw(now) })
}

// --- pack a column
const PACK = {
  clock: ['clock', 'The clock ticks about 30 times a second, with uneven gaps.', 'Slab draws a straight line through every 128 ticks and stores how far each tick is above it. Here that takes 15 bits each. A full timestamp takes 64.'],
  ids: ['row IDs', 'Rerun’s 16-byte row IDs go up by one.', 'Slab stores the first ID and the step. That’s 30 bytes for all 2,985 IDs. The .rrd uses about four bytes per row.'],
  joint: ['joint angles', 'Both formats keep all six angles per row at full precision.', 'Nearby angles start with the same bytes and end in noise. Slab groups the first bytes together, then the second bytes, and so on. That gives LZ4 more repeats to compress.'],
  camera: ['video', 'It’s video.', 'Neither format shrinks video the camera already compressed. That’s why files that are mostly video barely shrink.'],
}
function pack(box, columns) {
  const field = {}; for (const f of $$('figure', box)) field[f.dataset.who] = new Field($(':scope > canvas', f), 64, 64, 1)
  // How much smaller Slab's column is than the one in the .rrd, and why
  const gain = q => { const r = columns[q].rrd / columns[q].slab; return words(r > 1.1 ? ['Slab’s column is ', el('mark', {}, `${r < 9.95 ? r.toFixed(1) : count(r)}x`), ' smaller.'] : 'a draw.', `${PACK[q][1]} ${PACK[q][2]}`) }
  hold($('.say', box), Object.keys(PACK).map(gain)); let shown = false, now
  const tell = q => {
    for (const f of $$('figure', box)) { const c = columns[q], who = f.dataset.who, n = who === 'arrow' ? c.arrow : c[who]; $('.big', f).replaceChildren(size(n), el('small', {}, who === 'arrow' ? 'full column' : `${(n / c.arrow * 100).toFixed(n / c.arrow > .1 ? 0 : 1)}% of that`)); $(':scope > canvas', f).setAttribute('aria-label', `${size(n)}`) }
    $('.say .now', box).replaceChildren(...gain(q))
  }
  const draw = q => {
    const c = columns[q], b = Uint8Array.from(atob(c.bytes), x => x.charCodeAt(0)), bit = (i, k) => b[i] >> k & 1
    for (const f of $$('figure', box)) {
      const who = f.dataset.who, out = new Uint8Array(4096), share = who === 'arrow' ? null : c[`in${who}`]
      // Highest bit first, and numbers are stored lowest byte first, so each group of 8 bytes is turned round. IDs and video are drawn as they come.
      const flipped = q === 'clock' || q === 'joint', where = (i, k) => (i >> 3) * 64 + (flipped ? 7 - (i & 7) : i & 7) * 8 + 7 - k
      if (q === 'clock' && who === 'slab') {
        c.codes.forEach((v, r) => { for (let k = 0; k < c.wide; k++) out[r * 64 + 63 - k] = Math.floor(v / 2 ** k) % 2 ? RED : DARK })
      } else for (let i = 0; i < 512; i++) for (let k = 0; k < 8; k++) if (!share || BAYER[i >> 3 & 7][(k + (i & 7) * 3) & 7] * 8 < share[i]) out[where(i, k)] = bit(i, k) ? who === 'slab' ? RED : INK : who === 'slab' ? DARK : DIM
      if (q === 'ids' && who === 'slab') for (let k = 0; k < 240; k++) out[k] = c.how && (k * 7 + (k >> 3)) % 3 ? RED : DARK      // the 30 bytes, for all the rows
      field[who].to(out, null, 520)
    }
  }
  tabs($('.tabs', box), Object.entries(PACK).map(([k, v]) => [k, v[0]]), q => { now = q; tell(q); if (shown) draw(q) }); when(box, () => { shown = true; draw(now) })
}

// --- break one bit
const [WRONG, GONE, CAUGHT, FINE] = [0, 1, 2, 3], HOW = [[RED, 1], [RED, 1], [MID, .72], [DIM, .36]]
function differ(a, b) { if (typeof a === 'number' && typeof b !== 'number') return [`−${+a.toPrecision(4)}`.replace('−-', '−').replace(/^−(?=\d)/, a < 0 ? '−' : ''), b === '[]' ? 'nothing' : 'a list of numbers']; if (typeof a !== 'number' || typeof b !== 'number') return [String(a), String(b)]; for (let p = 4; p <= 12; p++) { const x = +a.toPrecision(p), y = +b.toPrecision(p); if (x !== y) return [x, y].map(v => { const s = Math.abs(v) >= 1e7 || v && Math.abs(v) < 1e-4 ? v.toExponential(2) : String(v); return s.replace('-', '−') }) } return [String(+a.toPrecision(6)).replace('-', '−'), 'a tiny bit different'] }
function flip(box, flips) {
  const COLS = 50, ROWS = Math.ceil(Math.max(flips.rrd.rows.length, flips.slab.rows.length) / COLS), all = {}, wipe = {}; let shown = false
  const tell = (head, text) => $('.picked', box).replaceChildren(...words(head, text))
  for (const f of $$('figure', box)) {
    const who = f.dataset.who, { rows, said } = flips[who], c = $(':scope > canvas', f), F = new Field(c, COLS, ROWS), color = new Uint8Array(F.n), big = new Float32Array(F.n).fill(1), order = new Float32Array(F.n); let on = -1
    rows.forEach((r, i) => { [color[i], big[i]] = HOW[r[1]]; order[i] = i / rows.length * .9 }); $('.size', f).textContent = `${count(rows.length)} tests`
    F.to(new Uint8Array(F.n).map((_, i) => i < rows.length ? FAINT : 0), new Float32Array(F.n).fill(.72), 0)
    F.mark = () => { if (on >= 0) { const x = on % COLS * F.cell, y = (on / COLS | 0) * F.cell, w = F.cell - F.hole; F.ctx.strokeStyle = PAL[PALE]; F.ctx.lineWidth = Math.max(1, F.hole); F.ctx.strokeRect(x - .5, y - .5, w + 1, w + 1) } }
    wipe[who] = () => { const was = on; on = -1; if (was >= 0) for (const k of [-COLS - 1, -COLS, -COLS + 1, -1, 0, 1, COLS - 1, COLS, COLS + 1]) if (was + k >= 0 && was + k < F.n) F.one(was + k) }
    const pick = i => {
      if (i < 0 || i >= rows.length || !shown) return; for (const w of Object.values(wipe)) w(); on = i; F.mark()
      const [at, kind, s, row, n, a, b] = rows[i], place = `Byte ${count(at)} in the ${who === 'rrd' ? '.rrd' : 'Slab'} file.`, [path, column] = said[s].split(' ')
      if (who === 'slab') return tell(kind === FINE ? 'values intact.' : 'read stopped.', `${place} ${kind === FINE ? 'That byte was unused. The full check still caught the flip.' : 'The checksum didn’t match. You got an error and no numbers.'}`)
      if (kind === GONE) return tell(b ? [`${a} is now `, el('span', { class: 'torn', style: 'display:inline-block;color:var(--bg)' }, b.replaceAll('\\', '')), '.'] : `${a} is gone.`, `${place} No error.`)
      if (kind === CAUGHT) return tell('read stopped.', `${place} The reader gave this error. “${said[s]}”`)
      if (kind === FINE) return tell('no damage to the data.', `${place} Every value matched.`)
      const more = n > 1 ? ` ${count(n)} rows changed.` : ''
      if (/sample/.test(column)) return tell('damaged video, no error.', `${place} Bytes changed in a frame from ${path}.`)
      const [x, y] = differ(a, b); if (/RowId/.test(column)) return tell('a row ID changed.', `${place} ${path}, row ${count(row)}.${more} No error.`)
      tell([`${x} became `, el('span', { class: 'torn', style: 'display:inline-block;color:var(--bg)' }, y)], `${place} ${/time/.test(column) ? 'Timestamp for ' : ''}${path}, row ${count(row)}.${more} No error.`)
    }
    c.addEventListener('pointerdown', e => pick(F.at(e))); c.style.cursor = 'crosshair'
    c.addEventListener('keydown', e => { const by = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -COLS, ArrowDown: COLS }[e.key]; if (by) { e.preventDefault(); e.stopPropagation(); pick(Math.max(0, Math.min(rows.length - 1, on + by))) } })
    all[who] = () => F.to(color, big, 2600, order); all[`${who} pick`] = pick
  }
  dots($('.key', box), [[RED, 1, 'wrong value, no error'], [MID, .72, 'stopped with an error'], [DIM, .36, 'values intact']])
  const n = (who, ...k) => flips[who].rows.filter(r => k.includes(r[1])).length, share = (name, w, c, f) => parts($('.shares', box), name, [['wrong', w], ['caught', c], ['fine', f]], w ? `${Math.round(w / (w + c + f) * 100)}% wrong` : 'none wrong'), M = flips.mcap
  share('.rrd', n('rrd', WRONG, GONE), n('rrd', CAUGHT), n('rrd', FINE)); const m = k => [M[k]['wrong values'] + M[k]['rows missing'], M[k].refused, M[k]['no harm']]
  share('MCAP, front to back', ...m('front to back')); share('MCAP, checks on', ...m('front to back, told to check')); share('Slab', 0, n('slab', CAUGHT), n('slab', FINE))
  // A few to start with: the arm that got a new name, readings that are far off, and what Slab does
  const far = flips.rrd.rows.map((r, i) => [r, i]).filter(([[, kind, s, , , a, b]]) => kind === WRONG && !/sample|RowId/.test(flips.rrd.said[s]) && typeof a === 'number' && typeof b === 'number' && Math.abs(a - b) > Math.abs(a)).map(x => x[1])
  const show = [['rrd', flips.rrd.rows.findIndex(r => r[1] === GONE)], ...[.1, .35].map(p => ['rrd', far[Math.floor(far.length * p)]]), ['slab', flips.slab.rows.findIndex((r, i) => i > 400 && r[1] === CAUGHT)], ...[.6, .85].map(p => ['rrd', far[Math.floor(far.length * p)]])]; let k = 0
  const more = () => { const [who, i] = show[k++ % show.length]; all[`${who} pick`](i) }; $('.more', box).onclick = more
  when(box, () => { shown = true; all.rrd(); all.slab(); more() })
}

// --- pull the plug
function plug(box, data) {
  const c = $('.plot canvas', box), x = c.getContext('2d'), slider = $('input', box), S = data.slab, N = 47, per = who => data[who].at(-1)[0] / 36, W = 480, H = 130, most = per('rrd') * 48
  const all = S.map(s => s[1]), mean = size(all.reduce((a, b) => a + b, 0) / all.length), [least, top] = [Math.min(...all), Math.max(...all)].map(b => (b / 1e6).toFixed(1))
  const draw = k => {
    c.width = W; c.height = H; c.style.width = '100%'; c.style.imageRendering = 'pixelated'; const y = b => Math.round(b / most * (H - 6))
    for (let i = 0; i < W; i++) { const q = (i / W) * 48, h = y(per('rrd') * q), m = y(per('mcap') * q); for (let j = 0; j < h; j++) { const lit = q <= k, t = BAYER[j & 7][i & 7]; if (j > h - 2 ? true : j === m ? true : t < (lit ? .3 : .07)) { x.fillStyle = PAL[j >= h - 2 ? lit ? INK : DIM : lit ? MID : DIM]; x.fillRect(i, H - 1 - j, 1, 1) } } }
    S.forEach(([, read], i) => { const l = Math.round((i + 1) / 48 * W) - 4, h = Math.max(1, y(read)); x.fillStyle = PAL[BG]; x.fillRect(l - 1, H - h - 1, 8, h + 1); x.fillStyle = PAL[i + 1 <= k ? RED : DARK]; x.fillRect(l, H - h, 6, h) })
    const l = Math.round(k / 48 * W); x.fillStyle = PAL[HOT]; for (let j = 0; j < H; j += 4) x.fillRect(l, j, 1, 2)
  }
  const go = () => {
    const k = Math.max(1, Math.min(N, +slider.value)), [, read] = S[k - 1], rrd = per('rrd') * k, mcap = per('mcap') * k; draw(k)
    bars($('.shares', box), [['rrd', '.rrd reads', rrd, size(rrd)], ['mcap', 'MCAP reads', mcap, size(mcap)], ['slab', 'Slab reads', read, size(read)]], most); slider.setAttribute('aria-valuetext', `when the .rrd reaches ${size(rrd)}`)
    say(box, [`power fails at ${size(rrd)}. Slab reads `, el('em', {}, size(read)), '.'], `It stays between ${least} and ${top} MB, however long the recording is.`)
    c.setAttribute('aria-label', `Bytes read to open an unfinished file as the recording grows. The .rrd and MCAP readers scan the whole file. Slab reads ${least} to ${top} MB.`)
  }
  $('.mean', box).textContent = mean; slider.addEventListener('input', go); go()
}
export async function demos() {
  const [d, c] = await Promise.all(['demo', 'columns'].map(n => fetch(`data/${n}.json`).then(r => r.json())))
  ask($('#ask'), d.reads); pack($('#pack'), c); flip($('#flip'), d.flips); plug($('#plug'), d.plug)
}
