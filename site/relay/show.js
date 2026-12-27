// A little show for a page: five machines, one after another, all flown by the same small network. It's simulated here and
// now, and different each time.
//
//   import { show } from './show.js'
//   const it = await show(document.querySelector('#here'))
//   it.turn(1); it.close()
//
// It takes the width of the box it's in, 16 to 9. The arrow keys, or a click on the arrows next to the machine's name, go from
// one machine to the next. It rests while nobody can see it. For people who'd rather have less motion it's a still picture.
// `machine` 0 to 4 is where it starts, and `seed` picks the course: from a million on, it's one that training never used.
import { connect, nothing } from './gpu.js'

const NAMES = ['quadcopter', 'plane', 'rover', 'boat', 'humanoid robot']
/// The arrows in the picture (`title` in web/game.blood): how many machines on, the dot in the middle of it, and which part of
/// each of its seven rows is black on the plate that lights up. A part is two dots wide.
const ARROWS = [[-1, 'previous machine', 149, 24, [7, 6, 5, 4, 5, 6, 7]], [1, 'next machine', 333, 24, [4, 5, 6, 7, 6, 5, 4]]]
const load = async name => { const r = await fetch(new URL(name, import.meta.url)); if (!r.ok) throw Error(`${name}: ${r.status}`); return r }

export async function show(box, { machine = 0, seed = 1e6 + crypto.getRandomValues(new Uint32Array(1))[0] % 1e9, card = true, timed = false, held = false } = {}) {
  const frame = document.createElement('div'), canvas = document.createElement('canvas'), over = document.createElement('div')
  frame.style.cssText = 'position:relative;width:100%;max-height:100%;aspect-ratio:16/9;display:grid;place-items:center;overflow:hidden;background:#0b0809'
  canvas.style.cssText = 'grid-area:1/1;display:block;image-rendering:pixelated'
  // Lies on the canvas and is as big, so a dot is as many percent of both.
  over.style.cssText = 'grid-area:1/1;position:relative;height:100%;pointer-events:none'
  canvas.setAttribute('role', 'img')
  frame.append(canvas, over)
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
    canvas.style.width = over.style.width = flat ? `${wide}px` : '100%'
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

  const lights = new Map(ARROWS.map(([by, label, x, y, rows]) => {
    const b = document.createElement('button'), across = n => `${n / 4.8}%`, down = n => `${n / 2.7}%`
    b.type = 'button'; b.setAttribute('aria-label', label)
    // Big enough for a thumb, and the plate is as big as the arrow needs.
    b.style.cssText = `position:absolute;left:${across(x)};top:max(0px,calc(${down(y)} - max(22px,${down(15)})));width:max(44px,${across(30)});height:max(44px,${down(30)});transform:translateX(-50%);border:0;padding:0;background:none;cursor:pointer;pointer-events:auto;touch-action:manipulation;-webkit-tap-highlight-color:transparent`
    const plate = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), path = document.createElementNS(plate.namespaceURI, 'path')
    plate.setAttribute('viewBox', '0 0 13 13'); plate.setAttribute('shape-rendering', 'crispEdges'); plate.setAttribute('aria-hidden', 'true')
    plate.style.cssText = `position:absolute;left:${across(x - 13)};top:${down(y - 13)};width:${across(26)};height:${down(26)};background:#dc1f3a;pointer-events:none;visibility:hidden`
    path.setAttribute('d', rows.map((n, row) => `M${n} ${row + 3}h1v1h-1z`).join('')); path.setAttribute('fill', '#0b0809'); plate.append(path)
    const why = new Set(), lit = (what, on) => { on ? why.add(what) : why.delete(what); plate.style.visibility = why.size ? 'visible' : 'hidden' }
    b.addEventListener('pointerenter', p => lit('over', p.pointerType !== 'touch')); b.addEventListener('pointerleave', () => { lit('over', false); lit('down', false) })
    b.addEventListener('pointerdown', () => lit('down', true)); for (const end of ['pointerup', 'pointercancel']) b.addEventListener(end, () => lit('down', false))
    b.addEventListener('focus', () => lit('focus', b.matches(':focus-visible'))); b.addEventListener('blur', () => lit('focus', false))
    b.addEventListener('click', () => turn(by))
    over.append(plate, b)
    return [by, lit]
  }))
  // The arrow lights up for a moment when its key is used, too.
  const key = by => { turn(by); lights.get(by)('key', true); setTimeout(lights.get(by), 160, 'key', false) }
  // Only while it's in sight, and never when the keys are meant for something else on the page.
  addEventListener('keydown', k => {
    if (!seen || k.defaultPrevented || k.repeat || k.ctrlKey || k.altKey || k.metaKey || k.shiftKey) return
    if (k.target instanceof Element && k.target.closest('input,textarea,select,[contenteditable],[role=slider],[role=tablist],[role=menu],video,audio')) return
    if (k.code === 'ArrowLeft') key(-1); else if (k.code === 'ArrowRight') key(1)
  }, { signal })

  name()
  wake()
  return {
    turn, stats, e, it, gpu, room,
    close: () => { quit.abort(); cancelAnimationFrame(asked); sizes.disconnect(); sights.disconnect(); e.web_close(it); gpu?.destroy(); frame.remove() },
  }
}
