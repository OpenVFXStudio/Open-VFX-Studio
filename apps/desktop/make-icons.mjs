// Puts the mark into the app: one step from the folder the mark is made in to every file and size the app uses. Run with
// Electron, which resizes and draws:
//   ../../node_modules/.pnpm/electron@45.6.1/node_modules/electron/dist/electron.exe make-icons.mjs <folder>
// Without a folder it makes the sizes again from what is here.
//
// Copied from the folder as they are:
//   icon-1024.png, ovs.ico                   assets/icon-master.png, icon-drawn.ico   the tile; the .ico's own sizes are used as drawn
//   clear-20/24/32/40.png                    ../studio/src/mark     the title bar's
//   rest-208.png, work-frames, done-frames   ../studio/src/mark     the orb's: at rest, at work, done (mark/player.ts)
// Made here: assets/icon.ico (16-256 px), icon-dev.ico (the same with a DEV band), icon.png (256 px), the studio's favicon and
// the core's mark for the sign-in page in the browser. The outputs are committed.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { app, BrowserWindow, nativeImage } from 'electron'

const here = (p) => fileURLToPath(new URL(p, import.meta.url))
const SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
const MARK = '../studio/src/mark/'
const COPIES = {
  'icon-1024.png': 'assets/icon-master.png',
  'ovs.ico': 'assets/icon-drawn.ico',
  'rest-208.png': `${MARK}rest.png`,
  'work-frames.webp': `${MARK}work-frames.webp`,
  'done-frames.webp': `${MARK}done-frames.webp`,
  ...Object.fromEntries([20, 24, 32, 40].map((n) => [`clear-${n}.png`, `${MARK}clear-${n}.png`])),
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

async function make() {
  const from = process.argv.slice(2).find((a) => !a.startsWith('-') && !a.endsWith('make-icons.mjs'))
  if (from) {
    const missing = Object.keys(COPIES).filter((f) => !existsSync(path.join(from, f)))
    if (missing.length) throw new Error(`${from} lacks ${missing.join(', ')}: nothing was changed`)
    mkdirSync(here(MARK), { recursive: true })
    for (const [file, to] of Object.entries(COPIES)) copyFileSync(path.join(from, file), here(to))
  }
  const master = nativeImage.createFromPath(here('assets/icon-master.png'))
  if (master.isEmpty()) throw new Error('assets/icon-master.png is missing or unreadable')
  const drawn = entries(here('assets/icon-drawn.ico'))
  const at = (size) => drawn.get(size) ?? master.resize({ width: size, height: size, quality: 'best' }).toPNG()
  const pngs = SIZES.map((size) => ({ size, data: at(size) }))
  writeFileSync(here('assets/icon.png'), at(256))
  writeFileSync(here('assets/icon.ico'), ico(pngs))
  writeFileSync(here('assets/icon-dev.ico'), ico(await withBand(pngs)))
  writeFileSync(here(`${MARK}icon-32.png`), at(32))
  writeFileSync(here('../../crates/ovs-core/assets/app-mark-96.png'), at(96))
  console.log(`${from ? `copied from ${from}; ` : ''}icons written: ${SIZES.join(', ')} px${[...drawn.keys()].length ? `, drawn: ${[...drawn.keys()].join(', ')}` : ''}`)
}
app.whenReady().then(make).then(
  () => app.quit(),
  (e) => {
    console.error(e.message)
    app.exit(1)
  },
)
