// WebGPU for Blood. Each object is a number there, and `env` has the functions that arcade.wasm imports. gpu.blood says
// what they do.
const FORMATS = ['r8uint', 'rg32uint', 'depth32float']

// Chrome may just be starting its graphics process again, before either answer. So it's asked more than once, soon at first.
// Never requests elevated limits, so everything stays within WebGPU's guaranteed default limits.
async function acquire(wantTimes, stop, tries = 11) {
  for (let i = 0; i < tries && !stop(); i++) {
    if (i) await new Promise(r => setTimeout(r, i < 20 ? Math.min(10 * 2 ** i, 250) : 4000))
    const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' }).catch(() => null)
    const times = wantTimes && !!adapter?.features.has('timestamp-query')
    const device = await adapter?.requestDevice({ requiredFeatures: times ? ['timestamp-query'] : [] }).catch(x => { if (i === tries - 1) throw x })
    if (device && !stop()) return { adapter, device, times }
    device?.destroy()
  }
  return null
}

function baseDotPx(w, h) {
  if (w % 480 === 0 && h % 270 === 0 && w / 480 === h / 270) {
    const k = w / 480
    const f = k < 2 ? 1 : k % 2 === 0 ? 2 : k % 3 === 0 ? 3 : k
    return k / f
  }
  return Math.max(Math.floor((w + 1079) / 1080), 1)
}

// Steps down world resolution to larger whole-pixel dots if card time won't hold 60 fps, with area-ratio hysteresis so it never flickers.
export function makeScaler(canvas, held) {
  let level = 0, slow = 0, fast = 0, samples = 0, lastUpAt = -1e9, upWait = 90
  // For `pace`: what is being tried, which gap the screen itself makes, and how many rounds to wait before finer dots.
  const gaps = []
  let tried = null, given = 0, rest = 4, wait = 4
  const maxLevel = () => {
    const w = Math.max(canvas.width, 1), b = baseDotPx(w, Math.max(canvas.height, 1))
    return Math.max(Math.floor(w / 320), b) - b
  }
  return {
    get level() { return held ? 0 : Math.min(level, maxLevel()) },
    reset() { slow = 0; fast = 0; gaps.length = 0; if (tried) level = tried.from; tried = null },
    sample(ms) {
      if (held || !(ms > 0 && ms < 200)) return
      samples++
      const cap = maxLevel()
      if (level > cap) level = cap
      if (ms > 11.0) {
        slow++; fast = 0
        if (slow >= 15) {
          if (level < cap) {
            level++
            if (samples - lastUpAt < 300) upWait = Math.min(upWait * 2, 1800)
          }
          slow = 0
        }
      } else {
        slow = Math.max(0, slow - 2)
        if (level > 0) {
          const d = baseDotPx(Math.max(canvas.width, 1), Math.max(canvas.height, 1)) + level
          const ratio = (d / (d - 1)) ** 2
          if (ms * ratio < 6.5) {
            fast++
            if (fast >= upWait) { level--; lastUpAt = samples; fast = 0; slow = 0 }
          } else fast = 0
        }
      }
    },
    // Without the card's own clock there are only the gaps between pictures, and a long one may be the screen's: a phone that
    // saves its battery gives a page 30 a second. So another size is a try for 24 pictures, taken back if it didn't help.
    pace(gap, work) {
      if (held || !(gap > 0 && gap < 150) || work > 10) return
      gaps.push(gap)
      if (gaps.length < 24) return
      const now = gaps.sort((a, b) => a - b)[12], cap = maxLevel()
      gaps.length = 0
      level = Math.min(level, cap)
      if (tried) {
        const { from, was } = tried
        tried = null
        if (level > from && now > was * 0.8) { level = from; given = was }
        if (level < from && now > was * 1.2) { level = from; rest = wait = Math.min(wait * 2, 512) }
        return
      }
      if (now < given * 0.8) given = 0
      const to = now > 20 && now > given * 1.2 && level < cap ? cap : level > 0 && --rest <= 0 ? level - 1 : level
      if (to !== level) { tried = { from: level, was: now }; level = to; rest = wait }
    },
  }
}

export async function connect(canvas, timed = false, held = false) {
  if (!navigator.gpu) return null
  let destroyed = false
  const wantTimes = timed || !held
  const got = await acquire(wantTimes, () => destroyed)
  if (!got) return null
  let adapter = got.adapter, device = got.device, hasTimes = got.times
  const page = canvas.getContext('webgpu'), format = navigator.gpu.getPreferredCanvasFormat()
  const errors = []
  const scaler = makeScaler(canvas, held)

  const things = [null], views = [null], free = [], modules = new Map(), pending = []
  const keep = (x, v = null) => { const i = free.pop() ?? things.length; things[i] = x; views[i] = v; return i }
  const shader = code => { let m = modules.get(code); if (!m) { m = device.createShaderModule({ code }); modules.set(code, m) } return m }
  let memory, buf = null, f32 = null, u32 = null, u8 = null, commands, pass
  let state = 1, recovering = false, boot = true, back = () => {}
  const sync = () => { if (buf !== memory.buffer) { buf = memory.buffer; f32 = new Float32Array(buf); u32 = new Uint32Array(buf); u8 = new Uint8Array(buf) } }
  const decoder = new TextDecoder()
  const text = (p, n) => { sync(); return decoder.decode(u8.subarray(p >>> 0, (p >>> 0) + (n >>> 0))) }
  const clockTook = []
  let clock = got.times ? makeClock(device, timed ? clockTook : null, held ? null : ms => scaler.sample(ms)) : null
  const colorAtt = [{ view: null, loadOp: 'clear', storeOp: 'store' }]
  const depthAtt = { view: null, depthLoadOp: 'clear', depthStoreOp: 'store', depthClearValue: 0 }
  const passDesc = { colorAttachments: colorAtt, depthStencilAttachment: undefined, timestampWrites: undefined }
  const compDesc = { timestampWrites: undefined }

  function clearResources() {
    for (let i = 1; i < things.length; i++) { things[i]?.destroy?.(); things[i] = null; views[i] = null }
    things.length = 1; views.length = 1; free.length = 0; modules.clear()
    clock?.destroy?.(); clock = null
  }

  function wire(dev) {
    device = dev
    page.configure({ device: dev, format })
    dev.onuncapturederror = e => { if (dev === device && state === 1) { errors.push(e.error.message); console.error(e.error.message) } }
    dev.lost.then(() => {
      if (destroyed || dev !== device) return
      state = 0; commands = null; pass = null
      clearResources()
      recover()
    })
  }

  async function recover() {
    if (recovering || destroyed) return
    recovering = true
    try {
      const next = await acquire(wantTimes, () => destroyed, Infinity)
      if (!next) return
      adapter = next.adapter; hasTimes = next.times
      wire(next.device)
      scaler.reset()
      clock = next.times ? makeClock(next.device, timed ? clockTook : null, held ? null : ms => scaler.sample(ms)) : null
      state = 2
    } finally { recovering = false }
    back()
  }

  wire(device)

  const env = {
    gpu_state: () => { if (state === 2) { state = 1; return 2 } return state },
    gpu_buffer: (size, usage) => state === 1 ? keep(device.createBuffer({ size: size >>> 0, usage })) : 0,
    gpu_texture: (w, h, f) => {
      if (state !== 1) return 0
      const t = device.createTexture({ size: [w, h], format: FORMATS[f],
        usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING | (f ? 0 : GPUTextureUsage.COPY_SRC) })
      return keep(t, t.createView())
    },
    gpu_drop: i => { if (state !== 1 || !things[i]) return; things[i].destroy?.(); things[i] = null; views[i] = null; free.push(i) },
    gpu_write_f32: (b, at, p, n) => { if (state !== 1) return; sync(); device.queue.writeBuffer(things[b], at >>> 0, f32, p >>> 2, n >>> 0) },
    gpu_write_u32: (b, at, p, n) => { if (state !== 1) return; sync(); device.queue.writeBuffer(things[b], at >>> 0, u32, p >>> 2, n >>> 0) },
    gpu_write_u8: (b, at, p, n) => { if (state !== 1) return; sync(); device.queue.writeBuffer(things[b], at >>> 0, u8, p >>> 0, n >>> 0) },
    gpu_pipeline: (p, n, q, m) => {
      if (state !== 1) return 0
      const about = JSON.parse(text(q, m)), module = shader(text(p, n))
      const desc = {
        layout: 'auto', vertex: { module, entryPoint: about.vertex },
        fragment: { module, entryPoint: about.fragment, targets: [{ format: about.target === 'canvas' ? format : about.target }] },
        primitive: { topology: about.topology },
        depthStencil: about.depth && { format: 'depth32float', depthCompare: about.depth, depthWriteEnabled: about.write },
      }
      if (!boot) return keep(device.createRenderPipeline(desc))
      const slot = keep(null)
      pending.push(device.createRenderPipelineAsync(desc).then(pipe => { if (!destroyed) things[slot] = pipe }))
      return slot
    },
    gpu_compute: (p, n) => {
      if (state !== 1) return 0
      const desc = { layout: 'auto', compute: { module: shader(text(p, n)), entryPoint: 'cull' } }
      if (!boot) return keep(device.createComputePipeline(desc))
      const slot = keep(null)
      pending.push(device.createComputePipelineAsync(desc).then(pipe => { if (!destroyed) things[slot] = pipe }))
      return slot
    },
    gpu_group: (pipe, p, n) => {
      if (state !== 1) return 0
      sync()
      const o = p >>> 2, entries = []
      for (let k = 0; k < (n >>> 0); k++) { const i = u32[o + k]; entries.push({ binding: k, resource: views[i] ?? { buffer: things[i] } }) }
      return keep(device.createBindGroup({ layout: things[pipe].getBindGroupLayout(0), entries }))
    },
    gpu_exec: (p, n) => {
      if (state !== 1) return
      sync()
      const o = p >>> 2, end = o + (n >>> 0)
      for (let i = o; i < end;) {
        const op = u32[i++]
        if (op === 1) {
          pass?.end()
          commands ??= device.createCommandEncoder()
          const c = u32[i++], d = u32[i++], cl = u32[i++]
          colorAtt[0].view = c ? views[c] : page.getCurrentTexture().createView()
          colorAtt[0].loadOp = c && !(cl & 1) ? 'load' : 'clear'
          if (d) {
            depthAtt.view = views[d]
            depthAtt.depthLoadOp = cl & 2 ? 'clear' : 'load'
            depthAtt.depthStoreOp = cl & 4 ? 'discard' : 'store'
            passDesc.depthStencilAttachment = depthAtt
          } else passDesc.depthStencilAttachment = undefined
          passDesc.timestampWrites = clock?.part(!c)
          pass = commands.beginRenderPass(passDesc)
        } else if (op === 2) {
          pass.setPipeline(things[u32[i++]])
          pass.setBindGroup(0, things[u32[i++]])
        } else if (op === 3) {
          const v = u32[i++], k = u32[i++], fv = u32[i++], fi = u32[i++]
          if (k) pass.draw(v, k, fv, fi)
        } else if (op === 4) {
          pass?.end(); pass = null
          commands ??= device.createCommandEncoder()
          const pipe = u32[i++], grp = u32[i++], zero = u32[i++], g = u32[i++]
          commands.clearBuffer(things[zero])
          compDesc.timestampWrites = clock?.part()
          const cp = commands.beginComputePass(compDesc)
          cp.setPipeline(things[pipe]); cp.setBindGroup(0, things[grp]); cp.dispatchWorkgroups(g); cp.end()
        } else if (op === 5) {
          pass.end(); pass = null
          clock?.resolve(commands)
          device.queue.submit([commands.finish()]); commands = null
          clock?.read()
        }
      }
    },
    gpu_wide: () => canvas.width,
    gpu_high: () => canvas.height,
    gpu_coarsen: () => scaler.level,
  }

  // For checks: the world as it was printed, one byte for each dot. It's the last texture of that kind.
  async function ink() {
    const t = things.findLast(t => t instanceof GPUTexture && t.format === 'r8uint')
    const row = Math.ceil(t.width / 256) * 256
    const to = device.createBuffer({ size: row * t.height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ })
    const c = device.createCommandEncoder()
    c.copyTextureToBuffer({ texture: t }, { buffer: to, bytesPerRow: row }, [t.width, t.height])
    device.queue.submit([c.finish()])
    await to.mapAsync(GPUMapMode.READ)
    const all = new Uint8Array(to.getMappedRange()), out = new Uint8Array(t.width * t.height)
    for (let y = 0; y < t.height; y++) out.set(all.subarray(y * row, y * row + t.width), y * t.width)
    to.destroy()
    return { width: t.width, height: t.height, dots: out }
  }
  function destroy() {
    if (destroyed) return
    destroyed = true; state = 0
    clearResources()
    page.unconfigure()
    device.onuncapturederror = null
    device.destroy()
    memory = buf = f32 = u32 = u8 = commands = pass = null
  }
  async function ready() {
    if (pending.length) { await Promise.all(pending); pending.length = 0 }
    boot = false
  }
  const i = adapter.info
  return {
    env, errors, ink, destroy, ready, scaler,
    pace: (gap, work) => scaler.pace(gap, work),
    resetPace: () => scaler.reset(),
    get hasTimestamps() { return hasTimes },
    get maxTex() { return device?.limits.maxTextureDimension2D ?? 8192 },
    get coarsen() { return scaler.level },
    get device() { return device },
    get clock() { return clock },
    use: m => { memory = m },
    // What to do once a lost card is there again. The canvas is empty then.
    onback: f => { back = f },
    name: [i.vendor, i.architecture, i.description].filter(Boolean).join(' '),
  }
}

// How long the card takes for each picture, from the start of the first pass to the end of the last.
function makeClock(device, took = null, onSample = null) {
  const set = device.createQuerySet({ type: 'timestamp', count: 8 })
  const from = device.createBuffer({ size: 64, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC })
  const spare = []
  const partsDesc = [0, 2, 4, 6].map(at => ({ querySet: set, beginningOfPassWriteIndex: at, endOfPassWriteIndex: at + 1 }))
  let n = 0, to = null, dead = false, seq = 0, active = false
  return {
    took: took ?? [],
    part: () => {
      if (n === 0) active = !!took || ((++seq & 1) === 0)
      if (!active) return undefined
      const k = n++
      return k < 4 ? partsDesc[k] : undefined
    },
    resolve: c => {
      const parts = n; n = 0; active = false
      if (!parts) return
      to = { parts, buffer: spare.pop() ?? device.createBuffer({ size: 64, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ }) }
      c.resolveQuerySet(set, 0, parts * 2, from, 0); c.copyBufferToBuffer(from, 0, to.buffer, 0, 64)
    },
    read: () => {
      if (!to) return
      const { parts, buffer } = to; to = null
      buffer.mapAsync(GPUMapMode.READ).then(() => {
        if (dead) { buffer.destroy(); return }
        const t = new BigUint64Array(buffer.getMappedRange())
        let sum = 0
        if (parts === 4) {
          const row = [Number(t[1] - t[0]) / 1e6, (Number(t[3] - t[2]) + Number(t[5] - t[4])) / 1e6, Number(t[7] - t[6]) / 1e6]
          sum = row[0] + row[1] + row[2]
          took?.push(row)
        } else {
          const r = []; for (let k = 0; k < parts; k++) { const d = Number(t[2 * k + 1] - t[2 * k]) / 1e6; r.push(d); sum += d }
          took?.push(r)
        }
        if (parts >= 3) onSample?.(sum)
        buffer.unmap(); spare.push(buffer)
      }, () => {})
    },
    destroy: () => { dead = true; set.destroy(); from.destroy(); for (const b of spare) b.destroy(); spare.length = 0 },
  }
}

// What arcade.wasm imports when there's no card. None of it is called then.
export const nothing = new Proxy({}, { get: () => () => 0 })
