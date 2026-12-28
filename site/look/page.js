import { calm } from './dots.js'
import { demos } from './demos.js'
const $ = (q, e = document) => e.querySelector(q), root = document.documentElement

// Use whole device pixels for the stone letters, the stack and the desktop simulation.
function fit() {
  const dpr = devicePixelRatio || 1, vw = root.clientWidth, phone = matchMedia('(max-width: 1007px)').matches, k = Math.floor(Math.min(vw - 32, 1160) * dpr / 480), wide = phone || k < 1 ? 0 : 480 * k / dpr
  const room = wide || vw - 32, art = matchMedia('(max-width: 899px)').matches ? 299 : 440
  root.style.setProperty('--art', `${Math.max(1, Math.floor(Math.min(room / art, 2) * dpr)) / dpr}px`)
  root.style.setProperty('--wide', wide ? `${wide}px` : '960px'); root.style.setProperty('--dot', `${wide ? wide / 480 : Math.max(1, Math.round(2 * dpr)) / dpr}px`)
}
fit(); addEventListener('resize', fit)

// The still picture is there until the simulation is, then it dissolves. If the simulation can't run, it stays.
import('../relay/show.js').then(async ({ show }) => { const box = $('.relay'), still = $('img', box); await show(box); box.classList.add('on'); setTimeout(() => still.remove(), calm.matches ? 0 : 700) }).catch(x => console.warn('relay 5 did not start', x))
demos().catch(console.error); import('./bench.js').then(m => m.bench()).catch(console.error)
