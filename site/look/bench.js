// The benchmark half of the page. Every number in it comes from data/results.json, which ../bench/sum.py makes.
import { bars, tabs, hold, pattern, el } from './bars.js'
const $ = (q, e = document) => e.querySelector(q)
const THEM = { rrd: '.rrd', mcap: 'MCAP', plain: 'MCAP, uncompressed' }, SAID = { rrd: '.rrd', mcap: 'MCAP', plain: 'uncompressed MCAP', lz4: 'MCAP with LZ4' }
const whose = w => w.startsWith('rrd') ? 'rrd' : { 'mcap zstd': 'mcap', 'mcap lz4': 'lz4', 'mcap plain': 'plain' }[w.split(',')[0]]
const commas = (x, d) => x.toLocaleString('en-US', { minimumFractionDigits: d, maximumFractionDigits: d })
const short = x => commas(x, x < 9.995 ? 2 : x < 99.95 ? 1 : 0)
const mega = b => commas(b / 1e6, b < 99.995e6 ? 2 : 1)
const times = r => `${r < 1.095 ? r.toFixed(2) : r < 9.95 ? r.toFixed(1) : commas(r, 0)}x`

// What was measured: its name, its unit, and how to print it
const SIZE = { unit: 'MB', print: mega, better: ['smaller', 'bigger'] }, MS = { unit: 'ms', print: short, better: ['faster', 'slower'] }, US = { ...MS, unit: 'µs' }
const SPEED = { unit: 'million rows a second', print: x => (x / 1e6).toFixed(2) }, MEMORY = { unit: 'MB', print: x => commas(x, 0) }
const M = {
  size: { name: 'size', ...SIZE }, 'one field': { name: 'one field', ...MS }, everything: { name: 'everything', ...MS }, 'value half': { name: 'one value', ...US }, tables: { name: 'three tables', ...MS },
  'value 99': US, 'jump half': US, 'jump 99': US, 'row rows/s': SPEED, 'batch rows/s': SPEED, 'row memory': MEMORY, 'batch memory': MEMORY,
}
const value = (m, x) => `${M[m].print(x)} ${M[m].unit}`

/// What a bar or a box shows for each of the four: whose it is, its name, how long it is and what it says.
function four(d, m, n) {
  const a = d.against[m][n], tell = v => value(m, v).replace(' million rows a second', 'M')
  return [['slab', 'Slab', a.rrd[2]], ['rrd', '.rrd', a.rrd[3]], ['mcap', 'MCAP', a.mcap[3]], ['plain', 'MCAP, uncompressed', a.plain[3]]].map(([who, name, v]) => [who, name, v, tell(v)])
}
const chart = (d, m, n, title, about) => { const box = el('div'); bars(box, four(d, m, n)); return el('div', { class: 'chart' }, el('h4', {}, title), el('p', {}, about), box) }

// --- one recording at a time
function recordings(box, d) {
  const about = hold($('.about', box), Object.values(d.recordings).map(r => r.about))
  const go = n => {
    const r = d.recordings[n], own = d.against['jump half'][n]
    about.textContent = r.about
    $('.charts', box).replaceChildren(
      chart(d, 'size', n, 'file size', 'On disk.'),
      chart(d, 'one field', n, 'one field', `${r.field[0].toUpperCase()}${r.field.slice(1)}, start to end.`),
      chart(d, 'everything', n, 'everything', 'The whole file, into memory.'),
      chart(d, 'tables', n, 'three tables', 'Signals lined up by time, as for training.'),
      chart(d, 'value half', n, 'one value, typical', 'One signal at one moment.'),
      chart(d, 'value 99', n, 'one value, slowest 1%', '99 out of 100 took less.'),
      ...(own ? [chart(d, 'jump half', n, 'video jump, typical', 'Every frame needed to show one moment.'),
        chart(d, 'jump 99', n, 'video jump, slowest 1%', '99 out of 100 took less.')] : []))
  }
  tabs($('.tabs', box), Object.entries(d.recordings).map(([n, r]) => [n, r.name]), go)
}

// --- how much Slab wins or loses by
const ROWS = ['size', 'one field', 'everything', 'value half', 'tables'], CLASS = { win: 'win1', lose: 'lose', same: 'same' }
const word = (m, how) => how === 'same' ? 'draw' : M[m].better[how === 'win' ? 0 : 1]
// What each row asks for: a few words beside its name, and a sentence once it's picked
const WHAT = {
  size: ['on disk', 'The whole file on disk.'], 'one field': ['start to end', 'One signal from start to end, like you’d need for a plot.'], everything: ['into memory', 'The whole file, loaded into memory.'],
  'value half': ['at one moment', 'One signal at one moment. Half of 1,000 lookups were faster.'], tables: ['lined up by time', 'Signals lined up by time, like you’d need for training. It’s the total for three tables.'],
}
const ARROW = ' Rerun also returns finished Arrow tables. In an earlier test, building those doubled Slab’s time.'
function score(box, d) {
  const names = Object.entries(d.recordings), grid = $('.grid', box); let them = 'rrd', at = [0, 0]
  const cell = (r, c) => grid.querySelectorAll('[role=gridcell]')[r * names.length + c]
  const tell = () => {
    const m = ROWS[at[0]], [n, r] = names[at[1]], [how, by, , , w, why] = d.against[m][n][them], other = SAID[whose(w)]
    $('.say', box).replaceChildren(el('b', {}, `${M[m].name}, ${r.name}: `, ...(how === 'same' ? [`a draw with ${other}`] : ['Slab is ', el('em', {}, `${times(by)} ${word(m, how)}`), ` than ${other}`])),
      el('ul', { class: 'four' }, ...four(d, m, n).map(([who, name, , says]) => el('li', {}, pattern(el('i'), who), el('span', {}, name), el('strong', {}, says)))),
      el('span', {}, `${WHAT[m][1]}${m === 'tables' && w && whose(w) === 'rrd' ? ARROW : ''}`),
      ...(why ? [el('span', {}, why === 'close' ? 'The times are within 10% of each other.' : 'The winner changes between the best and middle rounds.')] : []))
  }
  const pick = (r, c, focus) => {
    cell(...at).setAttribute('aria-selected', 'false'); cell(...at).tabIndex = -1; at = [r, c]; const b = cell(r, c); b.setAttribute('aria-selected', 'true'); b.tabIndex = 0; if (focus) b.focus()
    tell()
  }
  const wins = o => ROWS.flatMap(m => names.map(([n]) => d.against[m][n][o][0])).filter(x => x === 'win').length, tests = ROWS.length * names.length
  const beats = o => el('p', {}, `Slab beats ${SAID[o]} in `, el('mark', {}, `${wins(o)} of ${tests}`), ' tests.'), point = hold($('.point', box), Object.keys(THEM).map(beats))
  const draw = o => {
    them = o; point.replaceChildren(beats(o))
    grid.replaceChildren(el('div', { role: 'row' }, el('span', { class: 'corner', role: 'columnheader' }, el('span', { class: 'unseen' }, 'test')), ...names.map(([, r]) => el('span', { class: 'head', role: 'columnheader' }, r.name))),
      ...ROWS.map((m, r) => el('div', { role: 'row' }, el('span', { class: 'row', role: 'rowheader' }, M[m].name, ' ', el('small', {}, WHAT[m][0])), ...names.map(([n, x], c) => {
        const [how, by] = d.against[m][n][o], w = word(m, how), here = r === at[0] && c === at[1]
        return el('button', { type: 'button', role: 'gridcell', class: CLASS[how], tabIndex: here ? 0 : -1, 'aria-selected': `${here}`, 'aria-label': `${x.name}, ${M[m].name}, ${how === 'same' ? 'a draw' : `Slab is ${times(by)} ${w}`}`, onclick: () => pick(r, c) }, how === 'same' ? w : times(by), ...(how === 'same' ? [] : [el('small', {}, w)]))
      }))))
    tell()
  }
  const STEP = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] }
  grid.addEventListener('keydown', k => { const s = STEP[k.key]; if (!s) return; k.preventDefault(); pick(Math.max(0, Math.min(ROWS.length - 1, at[0] + s[0])), Math.max(0, Math.min(names.length - 1, at[1] + s[1])), true) })
  tabs($('.tabs', box), Object.entries(THEM), draw)
}

// --- while it records
function recorder(box, d) {
  // Slab again, but with every row forced to disk
  const safe = (chart, how) => { const m = `${how} rows/s`, l = four(d, m, 'log'), x = d.numbers[m].log['slab forced to disk'][0], box = el('div'); l.splice(1, 0, ['slab', 'Slab, power-safe', x, `${M[m].print(x)}M`]); bars(box, l); chart.lastChild.replaceWith(box); return chart }
  const two = (k, title, about) => [chart(d, `row ${k}`, 'log', `${title}, single rows`, about), chart(d, `batch ${k}`, 'log', `${title}, in batches`, about)], speed = two('rows/s', 'rows a second', 'Longer is better.')
  $('.charts', box).replaceChildren(safe(speed[0], 'row'), safe(speed[1], 'batch'), ...two('memory', 'peak memory', 'Shorter is better. Includes 4 MB for the input log.'))
  // Slab against the quickest of the others, whichever that is
  const next = how => ['rrd', 'mcap', 'plain', 'lz4'].map(o => [o, ...d.against[`${how} rows/s`].log[o]]).sort((a, b) => b[4] - a[4])[0], [who, verdict, by] = next('row'), [, , far] = next('batch')
  $('.point', box).replaceChildren('In batches, Slab records ', el('mark', {}, `${times(far)} faster`), ` than the next best. One row at a time, it’s ${verdict === 'same' ? 'a draw with' : `${times(by)} ${verdict === 'win' ? 'faster' : 'slower'} than`} ${SAID[who]}.`)
  const [, slow, worst] = d.numbers['batch rows/s'].log['slab forced to disk'], n = M['batch rows/s'].print
  $('.disk', box).replaceChildren(el('b', {}, 'Power-safe'), ` forces rows to disk every 100 ms. It’s what Slab does unless you turn it off. The other bars leave that to the operating system. A busy disk makes it cost more: batches got ${n(slow)}M instead of ${n(d.numbers['batch rows/s'].log['slab to the OS'][1])}M in the middle round, and ${n(worst)}M in the worst.`)
}

// --- where Slab loses or draws
function losses(box, d) {
  const all = (m, o, how) => Object.entries(d.against[m]).filter(([, w]) => w[o]?.[0] === how).map(([n, w]) => [n, w[o]])
  const row = (what, to, ...by) => el('tr', {}, el('th', { scope: 'row' }, what), el('td', {}, THEM[to]), el('td', {}, ...by))
  // How much by at most, and how often
  const most = (m, to, what, each = 'recordings') => { const l = all(m, to, 'lose'); return l.length ? row(what, to, 'Up to ', el('strong', {}, times(Math.max(...l.map(x => x[1][1])))), `, on ${l.length === Object.keys(d.against[m]).length ? 'all' : `${l.length} of`} ${Object.keys(d.against[m]).length} ${each}`) : null }
  const logged = (k, o) => ['row', 'batch'].map(h => d.against[`${h} ${k}`].log[o]), lean = logged('memory', 'mcap'), fast = logged('rows/s', 'plain')[0], rate = x => `${M['row rows/s'].print(x)}M`
  const size = d.numbers.size, grown = Object.values(size).map(w => w['mcap plain'] / w.slab)
  $('.lost tbody', box).replaceChildren(...[
    most('value half', 'plain', 'Reading one value'), most('everything', 'plain', 'Reading everything'), most('one field', 'plain', 'Reading one field'), most('tables', 'plain', 'Three tables'), most('jump half', 'plain', 'Video jumps', 'videos'), most('jump half', 'rrd', 'Video jumps', 'videos'),
    most('size', 'mcap', 'File size'), lean.every(x => x[0] === 'lose') ? row('Memory while recording', 'mcap', ...lean.flatMap((x, i) => [i ? ', or ' : '', el('strong', {}, `${M['row memory'].print(x[3])} MB`), ` against ${M['row memory'].print(x[2])}`]), ' in batches') : null,
    fast[0] === 'win' ? null : row('Recording single rows', 'plain', fast[0] === 'same' ? 'A draw to disk. MCAP wins when writing to memory' : `${rate(fast[3])} rows a second against ${rate(fast[2])}`),
  ].filter(Boolean))
  $('.point', box).replaceChildren('Uncompressed MCAP is faster at some reads, but its files are ', el('mark', {}, `${Math.min(...grown).toFixed(1)} to ${Math.max(...grown).toFixed(1)} times`), ' the size of Slab’s.')
}

export async function bench() {
  const d = await (await fetch(new URL('../data/results.json', import.meta.url))).json()
  score($('#score'), d); recordings($('#bars'), d); recorder($('#write'), d); losses($('#loses'), d)
}
