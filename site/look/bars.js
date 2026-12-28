// Bars printed in dots. Each format has its own pattern.
import { tile, BLUE } from './dots.js'
const rim = of => (x, y) => y === 0 || y === 6 || of(x, y)
const FILL = {
  slab: tile(2, 7, () => true, BLUE), rrd: tile(2, 7, rim((x, y) => (x + y) % 2)), mcap: tile(4, 7, rim((x, y) => (x + y) % 4 === 0)), plain: tile(4, 7, rim((x, y) => x === 1 && y === 3)),
  wrong: tile(2, 7, () => true), caught: tile(2, 7, rim((x, y) => (x + y) % 2)), fine: tile(4, 7, rim(() => false)),
}
export const pattern = (el, what) => { el.style.background = `url(${FILL[what]}) 0 0 / auto 14px`; el.dataset.is = what; return el }
export const el = (tag, about = {}, ...kids) => { const e = document.createElement(tag); for (const [k, v] of Object.entries(about)) k === 'class' ? e.className = v : k in e ? e[k] = v : e.setAttribute(k, v); e.append(...kids.filter(k => k != null)); return e }
/// One bar for each of `list`: whose it is, its name, how long, and what it says.
export function bars(box, list, most = Math.max(...list.map(b => b[2]))) {
  const old = box.children.length === list.length
  list.forEach(([who, name, v, says], k) => {
    const row = old ? box.children[k] : box.appendChild(el('div', {}, el('span', { class: 'name' }), el('span', { class: 'track' }, el('i'), el('b'))))
    row.className = 'bar'; row.children[0].textContent = name; row.setAttribute('aria-label', `${name}: ${says}`)
    const [i, b] = row.children[1].children; pattern(i, who).style.width = `calc((100% - 96px) * ${(v / most).toFixed(4)})`; i.style.minWidth = v > 0 ? '2px' : 0; b.textContent = says
  })
}
/// One bar in parts that add up to the whole.
export function parts(box, name, list, says) {
  const all = list.reduce((a, b) => a + b[1], 0); box.append(el('div', { class: 'bar', role: 'img', 'aria-label': `${name}: ${list.map(([k, n]) => `${n} ${k}`).join(', ')}` }, el('span', { class: 'name' }, name), el('span', { class: 'track', style: 'gap:0' }, ...list.filter(p => p[1]).map(([k, n]) => { const i = pattern(el('i'), k); i.style.width = `calc((100% - 110px) * ${n / all})`; return i }), el('b', { style: 'margin-left:10px' }, says))))
}
/// A strip of choices, of which one is chosen. The arrow keys go from one to the next, and Tab leaves the strip.
export function tabs(box, list, go, first = list[0][0]) {
  const press = k => { for (const b of box.children) { const on = b.dataset.k === k; b.setAttribute('aria-checked', on); b.tabIndex = on ? 0 : -1 } go(k) }
  box.setAttribute('role', 'radiogroup'); box.dataset.n = list.length
  box.replaceChildren(...list.map(([k, t]) => el('button', { type: 'button', role: 'radio', 'data-k': k, onclick: () => press(k) }, t)))
  box.onkeydown = e => {
    const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key]; if (!by || e.altKey || e.ctrlKey || e.metaKey) return
    e.preventDefault(); e.stopPropagation(); const kids = [...box.children], b = kids[(kids.indexOf(e.target) + by + kids.length) % kids.length]; b.focus(); press(b.dataset.k)
  }
  press(first); return press
}
/// Keeps `box` as tall as the longest of the texts it will ever have, so that nothing below it moves. Returns where to put the text.
export function hold(box, texts) {
  const now = el('div', { class: 'now' }); box.classList.add('hold')
  box.replaceChildren(now, ...texts.map(t => { const e = el('div', { class: 'ghost', 'aria-hidden': 'true' }); e.append(...[t].flat()); return e })); return now
}
export const size = b => b >= 1e8 ? `${(b / 1e6).toFixed(0)} MB` : b >= 1e6 ? `${(b / 1e6).toFixed(b >= 1e7 ? 1 : 2)} MB` : b >= 1e3 ? `${(b / 1e3).toFixed(b >= 1e5 ? 0 : 1)} KB` : `${b} bytes`
export const count = n => Math.round(n).toLocaleString('en-US')
