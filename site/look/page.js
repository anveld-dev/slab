import { calm } from './dots.js'
import { drip, name, width } from './blood.js'
import { el } from './bars.js'
import { demos } from './demos.js'
const $ = (q, e = document) => e.querySelector(q), root = document.documentElement

/// A column is a whole number of the simulation's 480 dots, so that nothing on the page is smeared.
function fit() {
  const dpr = devicePixelRatio || 1, vw = root.clientWidth, phone = matchMedia('(max-width: 1007px)').matches, k = Math.floor(Math.min(vw - 32, 1160) * dpr / 480), wide = phone || k < 1 ? 0 : 480 * k / dpr
  root.style.setProperty('--wide', wide ? `${wide}px` : '960px'); return { phone, wide: wide || vw, dot: wide ? wide / 480 : Math.max(1, Math.round(2 * dpr)) / dpr }
}
let blood, last = ''
function top() {
  const f = fit(), sig = JSON.stringify(f); if (sig === last) return; last = sig; blood?.close(); root.style.setProperty('--dot', `${f.dot}px`)
  const high = f.phone ? 72 : 84, wide = width(high) * f.dot; root.style.setProperty('--namewide', `${wide}px`)
  const hero = $('.hero'), tall = f.phone ? 142 * f.dot : $('.relay').offsetTop
  blood = drip($('.blood'), { dot: f.dot, wide: f.wide, tall, left: f.phone ? Math.round((f.wide / f.dot - width(high)) / 2) : 0, top: f.phone ? 22 : Math.round(60 / f.dot), high })
  if (f.phone) root.style.setProperty('--shot', '100%')
}
const names = () => { for (const s of document.querySelectorAll('.slab')) { const px = parseFloat(getComputedStyle(s).fontSize), dot = (parseFloat(root.style.getPropertyValue('--dot')) || 2) / (px < 26 ? 2 : 1), high = Math.round(px * .86 / dot), c = name(high, 3 + high); c.style.cssText = `width:${c.width * dot}px;height:${c.height * dot}px;image-rendering:pixelated;vertical-align:top;margin:${Math.round(px * .14)}px 0 ${-(c.height - high) * dot}px`; s.replaceChildren(c, el('span', { class: 'unseen' }, 'Slab')); s.classList.add('inked') } }
document.fonts.load('40px Anton').then(async () => { await document.fonts.ready; top(); names(); addEventListener('resize', top) })
// The still picture is there until the simulation is, then it dissolves. If the simulation can't run, it stays.
import('../relay/show.js').then(async ({ show }) => { const box = $('.relay'), still = $('img', box); await show(box); box.classList.add('on'); setTimeout(() => still.remove(), calm.matches ? 0 : 700) }).catch(x => console.warn('relay 5 did not start', x))
demos().catch(console.error); import('./bench.js').then(m => m.bench()).catch(console.error)
