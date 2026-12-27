// A little show for a page: five machines, one after another, all flown by the same small network. It's simulated here and
// now, and different each time.
//
//   import { show } from './show.js'
//   const it = await show(document.querySelector('#here'))
//   it.turn(1); it.close()
//
// It takes the width of the box it's in, 16 to 9. The arrow keys, or a click on its left or right edge, go from one machine to
// the next. It rests while nobody can see it. For people who'd rather have less motion it's a still picture.
// `machine` 0 to 4 is where it starts, and `seed` picks the course: from a million on, it's one that training never used.
import { connect, nothing } from './gpu.js'

const NAMES = ['quadcopter', 'plane', 'rover', 'boat', 'humanoid robot']
const load = async name => { const r = await fetch(new URL(name, import.meta.url)); if (!r.ok) throw Error(`${name}: ${r.status}`); return r }

export async function show(box, { machine = 0, seed = 1e6 + crypto.getRandomValues(new Uint32Array(1))[0] % 1e9, card = true, timed = false, held = false } = {}) {
  const frame = document.createElement('div'), canvas = document.createElement('canvas')
  frame.style.cssText = 'position:relative;width:100%;max-height:100%;aspect-ratio:16/9;display:grid;place-items:center;overflow:hidden;background:#0b0809'
  canvas.style.cssText = 'display:block;image-rendering:pixelated'
  canvas.setAttribute('role', 'img')
  frame.append(canvas)
  box.append(frame)
  const quit = new AbortController(), { signal } = quit

  const opening = card ? connect(canvas, timed, held).catch(x => { console.warn(x); return null }) : null
  // If it doesn't start, nothing stays behind, not even a card that only answers later.
  const fail = x => { frame.remove(); opening?.then(g => g?.destroy()); throw x }
  const [gpu, mod, net] = await Promise.all([
    opening,
    WebAssembly.compileStreaming(load('arcade.wasm')),
    load('policy.net').then(r => r.arrayBuffer()).then(b => new Uint8Array(b)),
  ]).catch(fail)
  const { exports: e } = await WebAssembly.instantiate(mod, { env: gpu?.env ?? nothing }).catch(fail)
  gpu?.use(e.memory)
  e.__wasm_call_ctors?.()
  const room = n => e.blood_alloc(n, 16) >>> 0

  // Fill the box at native device pixels; the card prints the world at whole device pixels per dot.
  // In a box that's flatter than 16 to 9 there's black on both sides. True if the canvas has another size now, and is empty.
  canvas.style.height = '100%'
  const fit = () => {
    const { clientWidth: all, clientHeight: high } = frame, dpr = devicePixelRatio || 1, lim = gpu?.maxTex ?? 8192
    if (!all || !high) return false
    const flat = all > (high + 1) * 16 / 9, wide = flat ? Math.round(high * 16 / 9) : all
    canvas.style.width = flat ? `${wide}px` : '100%'
    const [w, h] = gpu ? [wide, high].map(x => Math.max(1, Math.min(lim, Math.round(x * dpr)))) : [480, 270]
    if (canvas.width === w && canvas.height === h) return false
    canvas.width = w; canvas.height = h
    return true
  }
  fit()
  const size = 480 * 270 * 4, page = gpu ? null : canvas.getContext('2d'), picture = gpu ? 0 : room(size)
  const paint = () => page?.putImageData((e.web_picture(it, picture, size), new ImageData(new Uint8ClampedArray(e.memory.buffer, picture, size), 480, 270)), 0, 0)
  const at = room(net.length)
  new Uint8Array(e.memory.buffer, at, net.length).set(net)
  const it = e.web_open(gpu ? 1 : 0, at, net.length, machine, seed)
  e.blood_free(at, net.length)
  if (!it) fail(Error('policy.net was refused'))
  // Where the card won't have the shaders, the processor draws it.
  const refused = await gpu?.ready().then(() => null, x => x)
  if (refused) {
    console.warn(refused); e.web_close(it); gpu.destroy(); frame.remove()
    return show(box, { machine, seed, card: false, timed, held })
  }

  const stats = { ticks: 0, frames: 0, work: [], gaps: [], gpu: gpu?.name ?? 'none' }
  const name = () => canvas.setAttribute('aria-label', `A live simulation: a small neural network controls a ${NAMES[e.web_machine(it)]}.`)
  const calm = matchMedia('(prefers-reduced-motion: reduce)')
  const still = () => { e.web_skip(it, 420); paint(); name() }
  const turn = by => { e.web_turn(it, by); name(); if (calm.matches) still() }

  let seen = true, asked = 0, last = 0
  const draw = now => {
    asked = requestAnimationFrame(draw)
    const from = performance.now(), ticks = e.web_frame(it, now), work = performance.now() - from
    if (ticks) paint()
    if (last) {
      const gap = now - last
      stats.gaps.push(gap)
      if (!held && gpu && !gpu.hasTimestamps) gpu.pace(gap, work)
    }
    last = now
    stats.frames++; stats.ticks += ticks; stats.work.push(work)
    if (stats.work.length > 20000) for (const k of ['gaps', 'work']) stats[k].splice(0, 10000)
  }
  const wake = () => {
    cancelAnimationFrame(asked); last = 0; gpu?.resetPace?.()
    if (held || signal.aborted) return
    if (calm.matches) still(); else if (seen) asked = requestAnimationFrame(draw)
  }
  // The page is shown right after this, so an empty canvas can't wait for the next picture.
  const again = () => { if (!held) { e.web_skip(it, 0); paint() } }, sized = () => { if (fit()) again() }
  gpu?.onback(again)
  // Another zoom, or a screen with finer pixels, leaves the box as it was.
  const zoomed = () => matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener('change', () => { sized(); zoomed() }, { signal, once: true })
  zoomed()
  const sizes = new ResizeObserver(sized), sights = new IntersectionObserver(all => { seen = all.at(-1).isIntersecting; if (!calm.matches) wake() })
  sizes.observe(frame); sights.observe(frame)
  calm.addEventListener('change', wake, { signal })

  for (const [by, edge, label, arrow] of [[-1, 'left', 'previous machine', '‹'], [1, 'right', 'next machine', '›']]) {
    const b = document.createElement('button')
    b.type = 'button'; b.textContent = arrow; b.setAttribute('aria-label', label)
    b.style.cssText = `position:absolute;${edge}:0;top:0;height:100%;width:14%;border:0;padding:0;background:none;color:#ece9e2;font:32px ui-monospace,monospace;cursor:pointer;opacity:0;transition:opacity .15s`
    const lit = on => () => { b.style.opacity = on ? 0.9 : 0 }
    b.addEventListener('pointerenter', lit(true)); b.addEventListener('pointerleave', lit(false))
    b.addEventListener('focus', () => { if (b.matches(':focus-visible')) lit(true)() }); b.addEventListener('blur', lit(false))
    b.addEventListener('click', () => turn(by))
    frame.append(b)
  }
  // Only while it's in sight, and never when the keys are meant for something else on the page.
  addEventListener('keydown', k => {
    if (!seen || k.defaultPrevented || k.repeat || k.ctrlKey || k.altKey || k.metaKey || k.shiftKey) return
    if (k.target instanceof Element && k.target.closest('input,textarea,select,[contenteditable],[role=slider],[role=tablist],[role=menu],video,audio')) return
    if (k.code === 'ArrowLeft') turn(-1); else if (k.code === 'ArrowRight') turn(1)
  }, { signal })

  name()
  wake()
  return {
    turn, stats, e, it, gpu, room,
    close: () => { quit.abort(); cancelAnimationFrame(asked); sizes.disconnect(); sights.disconnect(); e.web_close(it); gpu?.destroy(); frame.remove() },
  }
}
