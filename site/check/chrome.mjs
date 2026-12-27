// Looks at the page in a Chrome of its own, without a window.
//
//   node check/chrome.mjs shots FOLDER [WIDTHxHEIGHT[@DPR] ...]   a picture of the top and of every article, at each size
//   node check/chrome.mjs run WIDTHxHEIGHT 'code'                 what some JavaScript on the page returns
//
//   node check/chrome.mjs top OUT.png WIDTHxHEIGHT 'code'         one picture, after some JavaScript
//
// PARTS=ask,flip takes only those. CALM=1 asks for less motion, and NOGPU=1 is a Chrome without WebGPU. SITE=folder looks at another copy.
import { spawn } from 'node:child_process'
import fs from 'node:fs'; import http from 'node:http'; import os from 'node:os'; import path from 'node:path'
const [,, what, ...rest] = process.argv, site = path.resolve(process.env.SITE ?? path.join(import.meta.dirname, '..'))
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json', '.png': 'image/png', '.woff2': 'font/woff2' }
const server = http.createServer((ask, to) => fs.readFile(path.join(site, path.normalize(new URL(ask.url, 'http://x').pathname).replace(/\/$/, '/index.html')), (bad, all) => { to.writeHead(bad ? 404 : 200, { 'content-type': TYPES[path.extname(new URL(ask.url, 'http://x').pathname) || '.html'] ?? 'application/octet-stream' }); to.end(all) })).listen(0, '127.0.0.1')
await new Promise(r => server.once('listening', r))
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'site-chrome-')), env = { ...process.env }; delete env.DISPLAY; delete env.WAYLAND_DISPLAY
const chrome = spawn('google-chrome', ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${home}`, '--no-first-run', '--mute-audio', '--hide-scrollbars', ...(process.env.FLAGS ? process.env.FLAGS.split(' ') : process.env.NOGPU ? ['--disable-features=WebGPU', '--disable-gpu'] : ['--enable-unsafe-webgpu', '--use-angle=gl', '--enable-features=Vulkan', '--ignore-gpu-blocklist']), 'about:blank'], { env, stdio: ['ignore', 'ignore', 'pipe'] })
const door = await new Promise((ok, no) => { let said = ''; chrome.stderr.on('data', d => { said += d; const m = said.match(/ws:\/\/\S+/); if (m) ok(new URL(m[0]).port) }); setTimeout(() => no(Error(`Chrome didn't start: ${said.slice(-400)}`)), 20000) })
export async function open(size, query = '') {
  const [, w, h, dpr = 1] = size.match(/(\d+)x(\d+)(?:@([\d.]+))?/), tab = await (await fetch(`http://127.0.0.1:${door}/json/new?about:blank`, { method: 'PUT' })).json(), wire = new WebSocket(tab.webSocketDebuggerUrl); await new Promise(r => wire.onopen = r)
  let id = 0; const waits = new Map(), said = []
  wire.onmessage = m => { const d = JSON.parse(m.data); if (d.id) waits.get(d.id)?.(d.result ?? d); else if (d.method === 'Runtime.exceptionThrown') said.push(d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text); else if (d.method === 'Runtime.consoleAPICalled' && /error|warning/.test(d.params.type)) said.push(`${d.params.type}: ${d.params.args.map(a => a.value ?? a.description).join(' ')}`); else if (d.method === 'Network.responseReceived' && d.params.response.status >= 400) said.push(`${d.params.response.status} ${d.params.response.url}`) }
  const call = (method, params = {}) => new Promise(r => { waits.set(++id, r); wire.send(JSON.stringify({ id, method, params })) })
  const run = async code => { const r = await call('Runtime.evaluate', { returnByValue: true, awaitPromise: true, expression: `(async () => { ${code} })()` }); if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result?.value }
  await call('Runtime.enable'); await call('Network.enable'); await call('Page.enable'); await call('Emulation.setDeviceMetricsOverride', { width: +w, height: +h, deviceScaleFactor: +dpr, mobile: +w < 700 })
  if (process.env.CALM) await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
  await call('Page.navigate', { url: `http://127.0.0.1:${server.address().port}/${query}` }); for (let i = 0; i < 100 && !await run('return document.readyState === "complete"').catch(() => 0); i++) await new Promise(r => setTimeout(r, 100))
  await new Promise(r => setTimeout(r, 1500)); const shot = async file => fs.writeFileSync(file, Buffer.from((await call('Page.captureScreenshot', { format: 'png' })).data, 'base64'))
  await call('Page.bringToFront'); return { run, shot, said, call, close: () => fetch(`http://127.0.0.1:${door}/json/close/${tab.id}`) }
}
const wait = ms => new Promise(r => setTimeout(r, ms))
try {
  if (what === 'shots') {
    const [folder, ...sizes] = rest; fs.mkdirSync(folder, { recursive: true })
    for (const size of sizes.length ? sizes : ['1440x900', '390x844@3']) {
      const p = await open(size), name = size.replace(/[^\d]+/g, '-'); await wait(1500); await p.shot(`${folder}/${name}-top.png`)
      const parts = await p.run(`return [...document.querySelectorAll('main > section.plain, article, footer')].map((e, i) => e.id || e.className + i)`)
      for (const [i, part] of parts.entries()) { if (process.env.PARTS && !process.env.PARTS.split(',').includes(part)) continue; await p.run(`document.documentElement.style.scrollBehavior = 'auto'; const e = [...document.querySelectorAll('main > section.plain, article, footer')][${i}]; scrollTo(0, e.getBoundingClientRect().top + scrollY - 20)`); await wait(['ask', 'pack'].includes(part) ? 1200 : part === 'flip' ? 3400 : 400); await p.shot(`${folder}/${name}-${part}.png`) }
      const wide = await p.run('return [document.documentElement.scrollWidth, innerWidth, [...document.querySelectorAll("body *")].filter(e => e.getBoundingClientRect().right > innerWidth + 1 && !e.closest(".scroll")).slice(0, 5).map(e => e.tagName + "." + e.className)]'); console.log(size, 'width', JSON.stringify(wide), p.said.length ? [...new Set(p.said)].join('\n') : 'nothing in the console'); await p.close()
    }
  } else if (what === 'top') { const p = await open(rest[1] ?? '1440x900'); await wait(2500); if (rest[2]) { await p.run(rest[2]); await wait(2500) } await p.shot(rest[0]); console.log(p.said.join('\n'))
  } else if (what === 'run') { const p = await open(rest[0]); console.log(JSON.stringify(await p.run(rest[1]), null, 1), p.said.join('\n')) }
} finally { chrome.kill(); server.close(); await new Promise(r => { chrome.once('exit', r); setTimeout(r, 3000) }); fs.rmSync(home, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 }) }
process.exit(0)
