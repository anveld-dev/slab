// The name, always in blood. In the headings it's a small still picture. At the top it drips: drops gather at the letters'
// lower edges, stretch, snap off and fall into a pool that makes waves. Move over the pool, or tap to drop some more.
import { BG, DARK, RED, HOT, PALE, RGB, BAYER, dice, print, calm } from './dots.js'

/// SLAB as a shape, `high` dots tall, cut from the font Anton.
function shape(high) {
  const c = document.createElement('canvas'), k = 5; c.width = high * 3 * k; c.height = high * 2 * k
  const x = c.getContext('2d', { willReadFrequently: true }); x.font = `${high * 1.15 * k}px Anton`; x.fillStyle = '#fff'; x.fillText('SLAB', 4 * k, high * 1.6 * k)      // Anton's letters stand taller than its line, so this starts from their feet
  const d = x.getImageData(0, 0, c.width, c.height).data, on = (i, j) => d[(j * c.width + i) * 4 + 3] > 127
  let l = c.width, r = 0, t = c.height, b = 0
  for (let j = 0; j < c.height; j++) for (let i = 0; i < c.width; i++) if (on(i, j)) { l = Math.min(l, i); r = Math.max(r, i + 1); t = Math.min(t, j); b = Math.max(b, j + 1) }
  const w = Math.round((r - l) * high / (b - t) * 1.08), m = new Uint8Array(w * high)
  for (let j = 0; j < high; j++) for (let i = 0; i < w; i++) m[j * w + i] = on(l + Math.floor((i + .5) / w * (r - l)), t + Math.floor((j + .5) / high * (b - t)))
  return { m, w, h: high }
}
/// Lit from the upper left, in dots.
function light(on, w, h, out, noise, edge, deep) {
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = y * w + x; if (!on[i]) continue
    const up = y === 0 || !on[i - w], left = x === 0 || !on[i - 1], down = y < h - 1 && !on[i + w], right = x === w - 1 || !on[i + 1], g = noise[i]
    out[i] = up && left ? PALE : left && g < .3 || up && g < .7 ? HOT : (down || right) && g < .75 || deep && g < deep(x, y) ? DARK : RED
    if (edge) for (const [q, ok] of [[i - 1, x > 0], [i + 1, x < w - 1], [i - w, y > 0], [i + w, y < h - 1]]) if (ok && !on[q]) out[q] = BG
  }
}
/// The name as a picture with a few short drips, `high` dots tall.
export function name(high, seed = 3) {
  const s = shape(high), room = Math.max(3, high >> 1), w = s.w + 2, h = high + room, on = new Uint8Array(w * h), r = dice(seed)
  for (let y = 0; y < high; y++) for (let x = 0; x < s.w; x++) on[y * w + x + 1] = s.m[y * s.w + x]
  for (let k = 0; k < Math.max(3, high >> 2); k++) { const x = 1 + Math.floor(r() * s.w); if (on[(high - 1) * w + x]) { const n = Math.floor((r() ** 1.5 * .8 + .2) * room * .8); for (let y = 0; y < n; y++) on[(high + y) * w + x] = 1 } }
  const out = new Uint8Array(w * h).fill(255); light(on, w, h, out, Float32Array.from({ length: w * h }, r), false, null); return print(out, w, h)
}

/// The top of the page. `dot` is the size of one dot in CSS pixels, `left` where the name starts, and `high` how tall it is.
export function drip(canvas, { dot, wide, tall, left, top, high }) {
  const W = Math.round(wide / dot), H = Math.round(tall / dot), s = shape(high), r = dice(Date.now() % 1e6), noise = Float32Array.from({ length: W * H }, r), solid = new Uint8Array(W * H), on = new Uint8Array(W * H)
  canvas.width = W; canvas.height = H; canvas.style.width = `${W * dot}px`; canvas.style.height = `${H * dot}px`
  const ctx = canvas.getContext('2d'), im = new ImageData(W, H), px = new Uint32Array(im.data.buffer), pic = new Uint8Array(W * H), wet = new Float32Array(W * H)
  for (let y = 0; y < s.h; y++) for (let x = 0; x < s.w; x++) if (s.m[y * s.w + x]) solid[(top + y) * W + left + x] = 1
  // Where a drop can hang: the lowest dot of a column, low enough in the letters
  const lips = []; for (let x = left + 1; x < left + s.w - 1; x++) for (let y = top + s.h - 1; y > top + s.h * .55; y--) if (solid[y * W + x] && !solid[(y + 1) * W + x]) { lips.push([x, y]); break }
  const REST = 7, FLOOR = H, up = new Float32Array(W), speed = new Float32Array(W); let drips = [], drops = [], wait = .3, clock = 0
  const push = (x, v, wideness = 2) => { for (let i = Math.max(1, Math.floor(x - 3 * wideness)); i < Math.min(W - 1, x + 3 * wideness); i++) speed[i] += v * Math.exp(-(((i - x) / wideness) ** 2)) }
  const start = () => { for (let k = 0; k < 8; k++) { const [x, y] = lips[Math.floor(r() * lips.length)]; if (drips.every(d => Math.abs(d.x - x) > 5)) { drips.push({ x, y0: y, y, v: 0, mass: .3, fed: 1.5 + r() * 4.5, thin: .9 }); return } } }
  function step(dt) {
    clock += dt; wait -= dt; if (wait < 0 && drips.length < 9) { start(); wait = .5 + r() * 1.3 }
    for (const d of drips) {
      if (d.gone) { d.y -= dt * 34 * (1 + (d.y - d.y0) / 20); d.thin = Math.max(.5, d.thin - dt); if (d.y <= d.y0) d.over = true; continue }          // what's left of the thread is pulled back up
      d.mass = Math.min(d.fed, d.mass + dt * 1.6); const pull = Math.max(0, d.mass - 1.2) * 13, hold = 5.5 + d.v * .4; d.v += (pull - d.v * hold * .32) * dt; d.y += d.v * dt
      const long = d.y - d.y0; d.thin = Math.max(.42, 1.15 - long / 34)
      if (d.mass > 1.2 && (long > 14 + d.fed * 6 || d.thin <= .43)) { drops.push({ x: d.x, y: d.y, vx: 0, vy: d.v, r: Math.cbrt(d.mass) * 1.15, first: true }); const beads = 1 + (long > 26); for (let k = 0; k < beads; k++) drops.push({ x: d.x, y: d.y - 5 - k * 6, vx: 0, vy: d.v * .5, r: .72 }); d.y -= 6; d.gone = true }
    }
    drips = drips.filter(d => !d.over)
    for (const p of drops) {
      p.vy += 150 * dt; p.y += p.vy * dt; p.x += p.vx * dt; const i = Math.round(p.x)
      if (i < 1 || i >= W - 1) { p.over = true; continue }
      if (p.y + p.r > FLOOR - REST - up[i]) { p.over = true; push(p.x, -p.vy * p.r * .55, 1 + p.r); if (p.first && p.vy > 60) for (let k = 0; k < 3 + p.r * 2; k++) drops.push({ x: p.x + (r() - .5) * 3, y: FLOOR - REST - 3, vx: (r() - .5) * 46, vy: -(18 + r() * 34) * Math.min(1.4, p.vy / 110), r: .4 + r() * .5 }) }
    }
    drops = drops.filter(p => !p.over)
    for (let k = 0; k < 3; k++) { const d = dt / 3; for (let i = 1; i < W - 1; i++) speed[i] += ((up[i - 1] + up[i + 1] - 2 * up[i]) * 1500 - up[i] * 7 - speed[i] * .9) * d; for (let i = 1; i < W - 1; i++) up[i] += speed[i] * d; up[0] = up[1]; up[W - 1] = up[W - 2] }
  }
  // Drops and threads are added up as fields, so they flow into one another
  const blob = (x, y, r, tallness = 1) => { const R = Math.ceil(r * 2.4); for (let j = Math.max(0, Math.floor(y - R * tallness)); j <= Math.min(H - 1, y + R * tallness); j++) for (let i = Math.max(0, Math.floor(x - R)); i <= Math.min(W - 1, x + R); i++) { const q = (i - x) ** 2 + ((j - y) / tallness) ** 2; wet[j * W + i] += r * r / Math.max(.05, q) } }
  function draw() {
    wet.fill(0); for (const d of drips) { const n = d.y - d.y0; for (let y = d.y0; y < d.y; y++) { const f = (y - d.y0) / Math.max(1, n), w = d.thin * (1 + .9 * Math.exp(-f * n / 2.2)); for (let i = -2; i <= 2; i++) if (d.x + i >= 0 && d.x + i < W) wet[Math.floor(y) * W + d.x + i] += w * w / Math.max(.3, i * i * 1.6) } blob(d.x, d.y, d.gone ? .8 : Math.cbrt(d.mass) * 1.1, 1.15) }
    for (const p of drops) blob(p.x, p.y, p.r, 1 + Math.min(.7, Math.abs(p.vy) / 260))
    for (let i = 0; i < W * H; i++) on[i] = solid[i] || wet[i] > 1
    for (let x = 0; x < W; x++) { const y0 = Math.max(0, Math.round(FLOOR - REST - up[x] - .7 * Math.sin(x * .045 + clock * .8) - .5 * Math.sin(x * .11 - clock * 1.1))); for (let y = y0; y < H; y++) on[y * W + x] = 1 }
    pic.fill(255); light(on, W, H, pic, print8, true, thick)
    for (let x = 0; x < W; x++) for (let y = H - 3; y < H; y++) if (noise[y * W + x] < (y - H + 4) * .22) pic[y * W + x] = DARK
    for (let i = 0; i < pic.length; i++) px[i] = pic[i] === 255 ? 0 : RGB[pic[i]]
    ctx.putImageData(im, 0, 0)
  }
  // Printed in the usual order of dots, with a little grain. The blood is darker where it has run together, low in the letters
  const print8 = Float32Array.from({ length: W * H }, (_, i) => .72 * BAYER[(i / W | 0) & 7][i % W & 7] + .28 * noise[i]), low = top + high, inside = new Float32Array(W * H)
  for (let y = top; y < low; y++) for (let x = left; x < left + s.w; x++) if (solid[y * W + x]) { let d = 0; while (d < 9 && solid[(y + d) * W + x + d]) d++; let u = 0; while (u < 9 && solid[(y - u) * W + x - u]) u++; inside[y * W + x] = (y - top) / high * .34 + (u - d) * .03 }
  const thick = (x, y) => y >= H - REST - 6 ? 0 : inside[y * W + x] + .07 * Math.sin(x * .07 + y * .045 - clock * .5)
  let asked = 0, last = 0, seen = true, late = 0; const quit = new AbortController(), { signal } = quit
  const frame = t => { asked = requestAnimationFrame(frame); late += Math.min(.1, last ? (t - last) / 1000 : 0); last = t; if (late < 1 / 60) return; while (late >= 1 / 60) { step(1 / 60); late -= 1 / 60 } draw() }
  const wake = () => { cancelAnimationFrame(asked); last = 0; if (calm.matches) draw(); else if (seen) asked = requestAnimationFrame(frame) }
  const where = e => { const b = canvas.getBoundingClientRect(); return [(e.clientX - b.left) / dot, (e.clientY - b.top) / dot] }
  canvas.addEventListener('pointermove', e => { const [x, y] = where(e); if (y > H - 26) push(x, Math.max(-14, Math.min(14, -(Math.abs(e.movementX) + e.movementY) * 1.2)), 3) }, { signal })
  canvas.addEventListener('pointerdown', e => { const [x, y] = where(e); if (!calm.matches && y < H - REST) drops.push({ x, y, vx: 0, vy: 0, r: 1.7, first: true }) }, { signal })
  const sight = new IntersectionObserver(a => { seen = a.at(-1).isIntersecting; if (!calm.matches) wake() }); sight.observe(canvas); calm.addEventListener('change', wake, { signal })
  if (!calm.matches) for (let k = 0; k < 160; k++) step(1 / 60); else for (let k = 0; k < 5; k++) { start(); drips.at(-1) && Object.assign(drips.at(-1), { y: drips.at(-1).y0 + 4 + r() * 14, mass: 1.2, thin: .8 }) }
  wake(); return { w: s.w * dot, close: () => { quit.abort(); cancelAnimationFrame(asked); sight.disconnect() } }
}
export const width = high => shape(high).w
