// Ten colours and whole dots. Everything on the page that isn't type is drawn with these.
export const PAL = ['#0b0809', '#260a10', '#2b2928', '#5d5a56', '#a5a29c', '#efede7', '#7a1224', '#dc1f3a', '#ff5a6c', '#ffe6e0']
export const [BG, FOG, FAINT, DIM, MID, INK, DARK, RED, HOT, PALE] = PAL.keys()
export const RGB = new Uint32Array(PAL.map(c => 0xff000000 | parseInt(c.slice(5), 16) << 16 | parseInt(c.slice(3, 5), 16) << 8 | parseInt(c.slice(1, 3), 16)))
export const calm = matchMedia('(prefers-reduced-motion: reduce)')

// The order dots go in, 8 by 8
const grow = m => m.length >= 8 ? m : grow([...m.map(r => [...r.map(x => 4 * x), ...r.map(x => 4 * x + 2)]), ...m.map(r => [...r.map(x => 4 * x + 3), ...r.map(x => 4 * x + 1)])])
export const BAYER = grow([[0]]).map(r => r.map(x => (x + .5) / 64))

/// The same number for the same seed, between 0 and 1.
export function dice(seed) { let s = seed * 0x9e3779b9 | 0; return () => { s = s + 0x6d2b79f5 | 0; let t = Math.imul(s ^ s >>> 15, 1 | s); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296 } }

/// A small picture of palette numbers as a canvas, where 255 is nothing.
export function print(pic, w, h) {
  const c = document.createElement('canvas'); c.width = w; c.height = h
  const im = new ImageData(w, h), out = new Uint32Array(im.data.buffer)
  for (let i = 0; i < pic.length; i++) if (pic[i] !== 255) out[i] = RGB[pic[i]]
  c.getContext('2d').putImageData(im, 0, 0); return c
}

/// A tile that repeats, from a function that says which colour the dot at x, y has.
export function tile(w, h, of) { const p = new Uint8Array(w * h); for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) p[y * w + x] = of(x, y); return print(p, w, h).toDataURL() }

/// Rows of square dots that turn into one another a few at a time. A dot is a colour and a size, 0 to 1.
export class Field {
  constructor(canvas, cols, rows, gap = 1) {
    Object.assign(this, { canvas, cols, rows, gap }); this.n = cols * rows; this.now = new Uint8Array(this.n); this.next = new Uint8Array(this.n); this.size = new Float32Array(this.n).fill(1); this.after = new Float32Array(this.n).fill(1)
    const r = dice(cols * 31 + rows); this.turn = Float32Array.from({ length: this.n }, r); this.ctx = canvas.getContext('2d'); this.fit(); new ResizeObserver(() => { if (canvas.parentElement.clientWidth !== this.wide) { this.fit(); this.all() } }).observe(canvas.parentElement)
  }
  fit() {
    const dpr = devicePixelRatio || 1; this.wide = this.canvas.parentElement.clientWidth; this.cell = Math.max(1, Math.floor(this.wide * dpr / this.cols)); this.hole = this.cell > 4 ? Math.max(1, Math.round(this.cell / 7 * this.gap)) : this.cell > 2 ? 1 : 0
    this.canvas.width = this.cell * this.cols; this.canvas.height = this.cell * this.rows; this.canvas.style.width = `${this.canvas.width / dpr}px`; this.canvas.style.height = `${this.canvas.height / dpr}px`
  }
  one(i) {
    const c = this.cell, x = i % this.cols * c, y = (i / this.cols | 0) * c, whole = c - this.hole, s = Math.max(1, Math.round(whole * this.size[i])), o = whole - s >> 1
    this.ctx.fillStyle = PAL[BG]; this.ctx.fillRect(x, y, c, c); if (this.now[i]) { this.ctx.fillStyle = PAL[this.now[i]]; this.ctx.fillRect(x + o, y + o, s, s) }
  }
  all() { for (let i = 0; i < this.n; i++) this.one(i); this.mark?.() }
  /// Goes to `color` and `size`, dot by dot in `time` ms. `order` between 0 and 1 says when each one goes; without it, it dissolves.
  to(color, size, time = 420, order = this.turn) {
    cancelAnimationFrame(this.asked); this.next.set(color); if (size) this.after.set(size); else this.after.fill(1)
    const left = []; for (let i = 0; i < this.n; i++) if (this.now[i] !== this.next[i] || this.size[i] !== this.after[i]) left.push(i)
    const from = performance.now(), step = t => {
      const p = calm.matches || !time ? 1 : Math.min(1, (t - from) / time); let k = 0
      for (const i of left) if (order[i] <= p) { this.now[i] = this.next[i]; this.size[i] = this.after[i]; this.one(i) } else left[k++] = i
      left.length = k; this.mark?.(); if (k) this.asked = requestAnimationFrame(step); else this.done?.()
    }
    if (calm.matches || !time) step(from); else this.asked = requestAnimationFrame(step)
  }
  at(e) { const b = this.canvas.getBoundingClientRect(), x = Math.floor((e.clientX - b.left) / b.width * this.cols), y = Math.floor((e.clientY - b.top) / b.height * this.rows); return x < 0 || y < 0 || x >= this.cols || y >= this.rows ? -1 : y * this.cols + x }
}

/// Calls `go` once, when most of `el` can be seen.
export function when(el, go) { const o = new IntersectionObserver(all => { if (all.some(x => x.isIntersecting)) { o.disconnect(); go() } }, { rootMargin: '0px 0px -30% 0px' }); o.observe(el) }
