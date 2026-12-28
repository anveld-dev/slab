// Two colours and whole dots, as on the first Macs, and blue in a few places: Slab in the charts, and what a reader fetches. What would be another colour is another kind of dot.
export const PAPER = '#e6e9e6', INK = '#15171a', BLUE = '#2646d6'
/// Kinds of dots: none, a square, an empty square, one without a gap round it, a cross, a speck, and a blue square.
export const [NONE, DOT, HOLLOW, FULL, CROSS, SPECK, READ] = [0, 1, 2, 3, 4, 5, 6]
/// Draws one of them in a cell of `c` pixels at x, y, `size` of the cell less its gap wide.
export function stamp(ctx, x, y, c, gap, kind, size = 1, color = INK) {
  ctx.fillStyle = PAPER; ctx.fillRect(x, y, c, c); if (!kind) return; ctx.fillStyle = kind === READ ? BLUE : color
  if (kind === FULL || kind === READ) return ctx.fillRect(x, y, c, c)
  const whole = c - gap, s = Math.max(1, Math.round(whole * (kind === SPECK ? .28 : size))), o = whole - s >> 1
  if (kind === CROSS) { const t = Math.max(1, Math.round(whole / 6)); for (let i = 0; i + t <= whole; i++) { ctx.fillRect(x + i, y + i, t, t); ctx.fillRect(x + whole - t - i, y + i, t, t) } return }
  ctx.fillRect(x + o, y + o, s, s); if (kind === HOLLOW) { const t = Math.max(1, Math.round(s / 6)); if (s > 2 * t) { ctx.fillStyle = PAPER; ctx.fillRect(x + o + t, y + o + t, s - 2 * t, s - 2 * t) } }
}
export const calm = matchMedia('(prefers-reduced-motion: reduce)')

// The order dots go in, 8 by 8
const grow = m => m.length >= 8 ? m : grow([...m.map(r => [...r.map(x => 4 * x), ...r.map(x => 4 * x + 2)]), ...m.map(r => [...r.map(x => 4 * x + 3), ...r.map(x => 4 * x + 1)])])
export const BAYER = grow([[0]]).map(r => r.map(x => (x + .5) / 64))

/// The same number for the same seed, between 0 and 1.
export function dice(seed) { let s = seed * 0x9e3779b9 | 0; return () => { s = s + 0x6d2b79f5 | 0; let t = Math.imul(s ^ s >>> 15, 1 | s); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296 } }

/// A tile that repeats, from a function that says whether the dot at x, y is `color`.
export function tile(w, h, on, color = INK) { const c = document.createElement('canvas'); c.width = w; c.height = h; const x = c.getContext('2d'); for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) { x.fillStyle = on(i, j) ? color : PAPER; x.fillRect(i, j, 1, 1) } return c.toDataURL() }

/// Rows of square dots that turn into one another a few at a time. A dot is a kind and a size, 0 to 1.
export class Field {
  constructor(canvas, cols, rows, gap = 1, color = INK) {
    Object.assign(this, { canvas, cols, rows, gap, color }); this.n = cols * rows; this.now = new Uint8Array(this.n); this.next = new Uint8Array(this.n); this.size = new Float32Array(this.n).fill(1); this.after = new Float32Array(this.n).fill(1)
    const r = dice(cols * 31 + rows); this.turn = Float32Array.from({ length: this.n }, r); this.ctx = canvas.getContext('2d'); this.fit(); new ResizeObserver(() => { if (canvas.parentElement.clientWidth !== this.wide) { this.fit(); this.all() } }).observe(canvas.parentElement)
  }
  fit() {
    const dpr = devicePixelRatio || 1; this.wide = this.canvas.parentElement.clientWidth; this.cell = Math.max(1, Math.floor(this.wide * dpr / this.cols)); this.hole = this.cell > 4 ? Math.max(1, Math.round(this.cell / 7 * this.gap)) : this.cell > 2 ? 1 : 0
    this.canvas.width = this.cell * this.cols; this.canvas.height = this.cell * this.rows; this.canvas.style.width = `${this.canvas.width / dpr}px`; this.canvas.style.height = `${this.canvas.height / dpr}px`
  }
  one(i) { const c = this.cell; stamp(this.ctx, i % this.cols * c, (i / this.cols | 0) * c, c, this.hole, this.now[i], this.size[i], this.color) }
  all() { for (let i = 0; i < this.n; i++) this.one(i); this.mark?.() }
  /// Goes to `kind` and `size`, dot by dot in `time` ms. `order` between 0 and 1 says when each one goes; without it, it dissolves.
  to(kind, size, time = 420, order = this.turn) {
    cancelAnimationFrame(this.asked); this.next.set(kind); if (size) this.after.set(size); else this.after.fill(1)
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
