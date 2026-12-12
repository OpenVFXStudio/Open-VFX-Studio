// Makes the app icons from the master (apps/desktop/assets/icon-master.png, 1024 px): assets/icon.png (256 px),
// assets/icon.ico (16-256 px, PNG entries), the studio's title-bar mark and favicon (apps/studio/src/app-mark.png,
// 64 px) and the core's mark for the sign-in page in the browser (crates/ovs-core/assets/app-mark-96.png, 96 px).
// The master was rendered with Z-Image Turbo (Apache-2.0) in OVS itself and cut out (DESIGN.md §2). Run with
// Electron, which resizes well:
//   ../../node_modules/.pnpm/electron@45.6.1/node_modules/electron/dist/electron.exe make-icons.mjs
// The outputs are committed; re-run only when the master changes.
import { writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { app, nativeImage } from 'electron'

const here = (p) => fileURLToPath(new URL(p, import.meta.url))
const SIZES = [16, 24, 32, 48, 64, 128, 256]

/** An .ico whose entries are PNGs (Windows Vista and later). */
function ico(pngs) {
  const head = Buffer.alloc(6 + 16 * pngs.length)
  head.writeUInt16LE(0, 0)
  head.writeUInt16LE(1, 2) // icon
  head.writeUInt16LE(pngs.length, 4)
  let offset = head.length
  pngs.forEach(({ size, data }, i) => {
    const e = 6 + 16 * i
    head.writeUInt8(size >= 256 ? 0 : size, e)
    head.writeUInt8(size >= 256 ? 0 : size, e + 1)
    head.writeUInt16LE(1, e + 4) // planes
    head.writeUInt16LE(32, e + 6) // bits per pixel
    head.writeUInt32LE(data.length, e + 8)
    head.writeUInt32LE(offset, e + 12)
    offset += data.length
  })
  return Buffer.concat([head, ...pngs.map((p) => p.data)])
}

app.whenReady().then(() => {
  const master = nativeImage.createFromPath(here('assets/icon-master.png'))
  if (master.isEmpty()) throw new Error('assets/icon-master.png is missing or unreadable')
  const at = (size) => master.resize({ width: size, height: size, quality: 'best' }).toPNG()
  const pngs = SIZES.map((size) => ({ size, data: at(size) }))
  writeFileSync(here('assets/icon.png'), pngs.at(-1).data)
  writeFileSync(here('assets/icon.ico'), ico(pngs))
  writeFileSync(here('../studio/src/app-mark.png'), at(64))
  writeFileSync(here('../../crates/ovs-core/assets/app-mark-96.png'), at(96))
  process.stdout.write(`icons written: ${SIZES.join(', ')} px, app-mark 64 and 96 px\n`)
  app.quit()
})
