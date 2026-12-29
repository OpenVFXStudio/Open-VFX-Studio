// The gate every HTML scene opens through, in a real browser, with a font, pictures and a script that arrive late.
// The page's own scripts have to find them there, in the preview's sandboxed frame too.
import { execFile } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const GATE = readFileSync(path.join(REPO, 'crates/ovs-render/src/scene/open_when_ready.js'), 'utf8')
const platform = process.platform === 'win32' ? 'win64' : process.platform === 'darwin' ? (process.arch === 'arm64' ? 'mac-arm64' : 'mac-x64') : 'linux64'
const chrome = process.env.OVS_CHROME || path.join(REPO, '.cache', 'chrome-headless-shell', platform, `chrome-headless-shell${process.platform === 'win32' ? '.exe' : ''}`)
const fontFile = ['C:/Windows/Fonts/impact.ttf', '/System/Library/Fonts/Supplemental/Impact.ttf'].find((f) => existsSync(f))

const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="321" height="123"/>'
const say = (what: string) => `parent.postMessage(JSON.stringify(${what}), '*')`
const pages: Record<string, string> = {
  // Text that stands there, text a script puts in, a picture: measured at once and again later.
  measured: `<!doctype html><html><head><style>@font-face{font-family:Own;src:url(/own.ttf)}@font-face{font-family:Own;src:url(/never.ttf);unicode-range:U+AC00-D7A3}
#x,#y{font:40px Own,monospace}</style></head><body><span id=x>iiiiiiii</span><span id=y></span><img id=i src=/late.svg><script>
y.textContent = 'wwww'
const now = () => [x.offsetWidth, y.offsetWidth, i.offsetWidth]
const once = now()
addEventListener('load', () => setTimeout(() => ${say('{ once, later: now() }')}, 900))</script></body></html>`,
  // The order a browser keeps, and what only looks like a script.
  order: `<!doctype html><html><head><script>order = ['head']
document.addEventListener('DOMContentLoaded', () => order.push('dom'))
addEventListener('load', () => { order.push('load'); ${say('{ order, mode: document.compatMode, scripts: document.scripts.length, state: document.readyState }')} })</script></head>
<body><!-- <script>order.push('comment')</script> --><template><script>order.push('template')</script></template><style>i::after{content:'<script>'}</style>
<script src=/late.js></script><script type=module>order.push('module')</script><script>order.push('body ' + ext + '<script>'.length)</script></body></html>`,
  // A frame that gets its size a moment later, and a word said to the page before it could listen.
  small: `<!doctype html><html><body><script>const at = [innerWidth, innerHeight]
addEventListener('message', (e) => ${say('{ at, heard: e.data }')})</script></body></html>`,
  // What does not come is not waited for: it fails at once.
  missing: `<!doctype html><html><head><style>@font-face{font-family:Own;src:url(/none.ttf)}body{font-family:Own}</style></head><body>x<img src=/none.png><script>
addEventListener('load', () => ${say('{ done: true }')})</script></body></html>`,
}
const frames: Record<string, string> = { small: '<style>iframe{width:0;height:0;border:0}</style><script>setTimeout(() => { document.querySelector("iframe").style.cssText = "width:640px;height:360px" }, 300)</script>' }
const gated = (page: string) =>
  `<!doctype html><html><head><meta charset="utf-8"><script>${GATE}\novsOpenWhenReady(${JSON.stringify(page).replaceAll('<', '\\u003c')})</script></head><body></body></html>`

describe.skipIf(!existsSync(chrome) || !fontFile)('a scene opens when what it is made of is there', () => {
  const asked: string[] = []
  const waiting = new Map<string, (said: string) => void>()
  let server: http.Server
  beforeAll(async () => {
    server = http.createServer((q, r) => {
      const url = q.url ?? '/'
      asked.push(url)
      const answer = (type: string, body: string | Buffer, late = 0, status = 200) =>
        setTimeout(() => r.writeHead(status, { 'content-type': type, 'access-control-allow-origin': '*', 'cache-control': 'no-store' }).end(body), late)
      const [, kind = '', name = ''] = url.split('/')
      if (url === '/own.ttf') return answer('font/ttf', readFileSync(fontFile!), 400)
      if (url === '/late.svg') return answer('image/svg+xml', svg, 600)
      if (url === '/late.js') return answer('text/javascript', 'var ext = 1', 200)
      if (url === '/hold.svg') return void waiting.set('hold', () => answer('image/svg+xml', svg))
      if (kind === 'said') {
        waiting.get('said')?.(decodeURIComponent(name))
        waiting.get('hold')?.('')
        waiting.delete('hold')
        return answer('text/plain', '')
      }
      if (kind === 'plain' || kind === 'gated') return answer('text/html', kind === 'gated' ? gated(pages[name]!) : pages[name]!)
      // The preview's frame: sandboxed, of no origin. The picture keeps the browser there until the page has spoken.
      if (kind === 'frame')
        return answer('text/html', `<!doctype html><body><script>addEventListener('message', (e) => fetch('/said/' + encodeURIComponent(e.data)))</script><iframe sandbox=allow-scripts onload="this.contentWindow.postMessage('go', '*')" src="/${name.replace('-', '/')}"></iframe>${frames[name.split('-')[1]!] ?? ''}<img src=/hold.svg>`)
      return answer('text/plain', 'not there', 0, 404)
    })
    await new Promise<void>((done) => server.listen(0, '127.0.0.1', done))
  })
  afterAll(() => server?.close())

  const open = async (page: string): Promise<Record<string, unknown>> => {
    asked.length = 0
    const said = new Promise<string>((r) => waiting.set('said', r))
    const child = execFile(chrome, ['--dump-dom', '--timeout=20000', `http://127.0.0.1:${(server.address() as AddressInfo).port}/frame/${page}`], () => {})
    const closed = new Promise((r) => child.on('close', r))
    const out = JSON.parse(await said) as Record<string, unknown>
    child.kill()
    await closed
    return out
  }

  it('its first line measures its own font and its pictures', { timeout: 30_000 }, async () => {
    const plain = await open('plain-measured')
    expect(plain.once, 'a browser alone runs the script before them').not.toEqual(plain.later)
    const { once, later } = await open('gated-measured')
    expect(once).toEqual(later)
    expect(later).toEqual(plain.later)
    expect(asked, 'letters the page does not hold').not.toContain('/never.ttf')
  })
  it('its scripts run in the order a browser runs them', { timeout: 30_000 }, async () => {
    const plain = await open('plain-order')
    expect(await open('gated-order')).toEqual(plain)
    expect(plain.order).toEqual(['head', 'body 18', 'module', 'dom', 'load'])
  })
  it('it opens once its frame has a size, and hears what was said to it before', { timeout: 30_000 }, async () => {
    expect((await open('plain-small')).at, 'a browser alone').toEqual([0, 0])
    expect(await open('gated-small')).toEqual({ at: [640, 360], heard: 'go' })
  })
  it('a file that is not there keeps nothing waiting', { timeout: 30_000 }, async () => {
    const from = Date.now()
    expect(await open('gated-missing')).toEqual({ done: true })
    expect(Date.now() - from).toBeLessThan(5000)
  })
})
