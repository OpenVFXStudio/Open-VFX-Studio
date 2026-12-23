// Puts the mark into the app: one step from the folder the mark is made in to every file and size the app uses. Run with
// Electron, which resizes and draws:
//   ../../node_modules/.pnpm/electron@45.6.1/node_modules/electron/dist/electron.exe make-icons.mjs <folder>
// Without a folder it makes the sizes again from what is here.
//
// Copied from the folder (the website repository's brand/mark) as they are:
//   icons/icon-1024.png                 assets/icon-master.png   the tile
//   icons/icon-16 ... 256.png           assets/icon-drawn.ico    the tile drawn for each size, used as drawn (the folder's own
//                                       ovs.ico holds its small sizes as bitmaps, which nothing here reads)
//   icons/clear-20/24/32/40.png         ../studio/src/mark     the title bar's
//   icons/icon-512.png, site/work.webp  assets/loading.png, loading.webp   the loading screen, still and moving (src/splash.ts)
// Made from it: app/*-frames.webp, frames.json   ../studio/src/mark     the orb's (mark/player.ts), its pictures half as large
//   (104 px, for a button of 52: the sheets as they come are 20 MB in memory), and the first one, the mark at rest.
// Made here: assets/icon.ico (16-256 px), icon-dev.ico (the same with a DEV band), icon.icns (the Mac's, with room around the tile), icon.png (256 px), the studio's favicon and
// the core's mark for the sign-in page in the browser. The outputs are committed.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { app, BrowserWindow, nativeImage } from 'electron'

const here = (p) => fileURLToPath(new URL(p, import.meta.url))
const SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
const MARK = '../studio/src/mark/'
const COPIES = {
  'icons/icon-1024.png': 'assets/icon-master.png',
  'icons/icon-512.png': 'assets/loading.png',
  'site/work.webp': 'assets/loading.webp',
  ...Object.fromEntries([20, 24, 32, 40].map((n) => [`icons/clear-${n}.png`, `${MARK}clear-${n}.png`])),
}
const DRAWN = [16, 20, 24, 32, 40, 48, 64, 128, 256]
const PIECES = ['start', 'work', 'stop', 'done']
const CELL = 104

/** The orb's sheets, smaller, and what the player knows of them. */
async function sheets(from) {
  const made = JSON.parse(readFileSync(path.join(from, 'app/frames.json'), 'utf8'))
  const win = new BrowserWindow({ show: false })
  await win.loadURL('data:text/html,<canvas></canvas>')
  const draw = (file, w, h, sx, sy, sw, sh, type) =>
    win.webContents.executeJavaScript(`(async () => {
      const img = new Image(); img.src = 'data:image/webp;base64,${readFileSync(path.join(from, 'app', file)).toString('base64')}'; await img.decode()
      const c = document.querySelector('canvas'); c.width = ${w}; c.height = ${h}
      const g = c.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(img, ${sx}, ${sy}, ${sw}, ${sh}, 0, 0, ${w}, ${h})
      return c.toDataURL('image/${type}', 0.92)
    })()`).then((url) => Buffer.from(url.split(',')[1], 'base64'))
  const known = {}
  for (const p of PIECES) {
    const { file, frames, rows } = made.files[p]
    const { cell, columns } = made
    writeFileSync(here(`${MARK}${p}-frames.webp`), await draw(file, columns * CELL, rows * CELL, 0, 0, columns * cell, rows * cell, 'webp'))
    // The last picture of the start is the first of the work: it is shown once.
    const shown = p === 'start' ? frames - 1 : frames
    known[p] = { frames: shown, seconds: +(shown / made.fps).toFixed(4) }
    if (p === 'done') writeFileSync(here(`${MARK}rest.png`), await draw(file, CELL, CELL, 0, 0, cell, cell, 'png'))
  }
  writeFileSync(here(`${MARK}frames.json`), JSON.stringify(known, null, 2) + '\n')
  win.destroy()
}

/** An .ico whose entries are PNGs (Windows Vista and later). */
function ico(pngs) {
  const head = Buffer.alloc(6 + 16 * pngs.length)
  head.writeUInt16LE(1, 2) // icon
  head.writeUInt16LE(pngs.length, 4)
  let offset = head.length
  pngs.forEach(({ size, data }, i) => {
    const e = 6 + 16 * i
    head.writeUInt8(size % 256, e)
    head.writeUInt8(size % 256, e + 1)
    head.writeUInt16LE(1, e + 4) // planes
    head.writeUInt16LE(32, e + 6) // bits per pixel
    head.writeUInt32LE(data.length, e + 8)
    head.writeUInt32LE(offset, e + 12)
    offset += data.length
  })
  return Buffer.concat([head, ...pngs.map((p) => p.data)])
}
function entries(file) {
  const b = readFileSync(file)
  return new Map(
    Array.from({ length: b.readUInt16LE(4) }, (_, i) => {
      const e = 6 + 16 * i
      const at = b.readUInt32LE(e + 12)
      return [b[e] || 256, b.subarray(at, at + b.readUInt32LE(e + 8))]
    }),
  )
}

/** The band that tells a run from the source from the installed app; its word only where it can be read. */
async function withBand(pngs) {
  const win = new BrowserWindow({ show: false })
  await win.loadURL('data:text/html,<canvas></canvas>')
  const draw = (size, src) =>
    win.webContents.executeJavaScript(`(async () => {
      const img = new Image(); img.src = ${JSON.stringify(src)}; await img.decode()
      const n = ${size}, c = document.querySelector('canvas'); c.width = c.height = n
      const g = c.getContext('2d'); g.drawImage(img, 0, 0)
      const top = Math.round(n * (n < 24 ? 0.75 : 0.66))
      g.globalCompositeOperation = 'source-atop'
      g.fillStyle = '#f59e0b'; g.fillRect(0, top, n, n - top)
      if (n >= 24) {
        g.fillStyle = '#111'; g.textAlign = 'center'; g.textBaseline = 'alphabetic'
        g.font = '700 ' + n * 0.27 + 'px "Segoe UI"'
        g.fillText('DEV', n / 2, top + (n - top) / 2 + n * 0.097)
      }
      return c.toDataURL('image/png')
    })()`)
  const out = []
  for (const { size, data } of pngs) out.push({ size, data: Buffer.from((await draw(size, `data:image/png;base64,${data.toString('base64')}`)).split(',')[1], 'base64') })
  win.destroy()
  return out
}

/** The Mac's icon: its tiles fill 824 of 1024, so ours would stand out larger than every other in the Dock. */
const ICNS = { icp4: 16, icp5: 32, ic11: 32, ic12: 64, ic07: 128, ic13: 256, ic08: 256, ic14: 512, ic09: 512, ic10: 1024 }
async function icns(master) {
  const win = new BrowserWindow({ show: false })
  await win.loadURL('data:text/html,<canvas></canvas>')
  const parts = []
  for (const [type, n] of Object.entries(ICNS)) {
    const url = await win.webContents.executeJavaScript(`(async () => {
      const img = new Image(); img.src = 'data:image/png;base64,${master.toString('base64')}'; await img.decode()
      const n = ${n}, c = document.querySelector('canvas'); c.width = c.height = n
      const g = c.getContext('2d'); g.imageSmoothingQuality = 'high'
      const w = Math.round(n * 824 / 1024 / 2) * 2, at = (n - w) / 2
      g.drawImage(img, at, at, w, w)
      return c.toDataURL('image/png')
    })()`)
    const png = Buffer.from(url.split(',')[1], 'base64')
    const head = Buffer.alloc(8)
    head.write(type, 0, 'latin1')
    head.writeUInt32BE(png.length + 8, 4)
    parts.push(head, png)
  }
  win.destroy()
  const body = Buffer.concat(parts)
  const head = Buffer.alloc(8)
  head.write('icns', 0, 'latin1')
  head.writeUInt32BE(body.length + 8, 4)
  return Buffer.concat([head, body])
}

async function make() {
  const from = process.argv.slice(2).find((a) => !a.startsWith('-') && !a.endsWith('make-icons.mjs'))
  if (from) {
    const missing = [...Object.keys(COPIES), ...DRAWN.map((n) => `icons/icon-${n}.png`), 'app/frames.json', ...PIECES.map((p) => `app/${p}-frames.webp`)].filter((f) => !existsSync(path.join(from, f)))
    if (missing.length) throw new Error(`${from} lacks ${missing.join(', ')}: nothing was changed`)
    mkdirSync(here(MARK), { recursive: true })
    for (const [file, to] of Object.entries(COPIES)) copyFileSync(path.join(from, file), here(to))
    writeFileSync(here('assets/icon-drawn.ico'), ico(DRAWN.map((size) => ({ size, data: readFileSync(path.join(from, `icons/icon-${size}.png`)) }))))
    await sheets(from)
  }
  const master = nativeImage.createFromPath(here('assets/icon-master.png'))
  if (master.isEmpty()) throw new Error('assets/icon-master.png is missing or unreadable')
  const drawn = entries(here('assets/icon-drawn.ico'))
  const at = (size) => drawn.get(size) ?? master.resize({ width: size, height: size, quality: 'best' }).toPNG()
  const pngs = SIZES.map((size) => ({ size, data: at(size) }))
  writeFileSync(here('assets/icon.png'), at(256))
  writeFileSync(here('assets/icon.ico'), ico(pngs))
  writeFileSync(here('assets/icon-dev.ico'), ico(await withBand(pngs)))
  writeFileSync(here('assets/icon.icns'), await icns(readFileSync(here('assets/icon-master.png'))))
  for (const n of [20, 24, 32, 40]) writeFileSync(here(`${MARK}icon-${n}.png`), at(n))
  writeFileSync(here('../../crates/ovs-core/assets/app-mark-96.png'), at(96))
  console.log(`${from ? `copied from ${from}; ` : ''}icons written: ${SIZES.join(', ')} px${[...drawn.keys()].length ? `, drawn: ${[...drawn.keys()].join(', ')}` : ''}`)
}
// Electron quits by itself when its last window goes; here one goes between two steps.
app.on('window-all-closed', () => {})
app.whenReady().then(make).then(
  () => app.quit(),
  (e) => {
    console.error(e?.message ?? e)
    app.exit(1)
  },
)
