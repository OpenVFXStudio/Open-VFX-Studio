// The icons Windows shows (made by make-icons.mjs): every size it asks for, and a run from the source is told apart.
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { expect, it } from 'vitest'

function entries(name: string) {
  const b = readFileSync(path.join(__dirname, '../assets', name))
  return Array.from({ length: b.readUInt16LE(4) }, (_, i) => {
    const e = 6 + 16 * i
    const at = b.readUInt32LE(e + 12)
    return { size: b[e] || 256, png: b.subarray(at, at + b.readUInt32LE(e + 8)) }
  })
}
const SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]

it.each(['icon.ico', 'icon-dev.ico'])('%s has every size Windows wants, each a picture of that size', (name) => {
  const all = entries(name)
  expect(all.map((e) => e.size)).toEqual(SIZES)
  for (const { size, png } of all) expect([png.toString('latin1', 1, 4), png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual(['PNG', size, size])
})

it('the small sizes are the ones drawn for them, not shrunk', () => {
  const drawn = new Map(entries('icon-drawn.ico').map((e) => [e.size, e.png]))
  for (const { size, png } of entries('icon.ico')) if (drawn.has(size)) expect(png.equals(drawn.get(size)!), String(size)).toBe(true)
})

it('no picture of the marked icon is one of the installed app’s', () => {
  const ours = entries('icon.ico')
  entries('icon-dev.ico').forEach((e, i) => expect(e.png.equals(ours[i]!.png), String(e.size)).toBe(false))
})

it('the Mac’s icon has every size macOS wants, each a picture of that size', () => {
  const b = readFileSync(path.join(__dirname, '../assets/icon.icns'))
  expect([b.toString('latin1', 0, 4), b.readUInt32BE(4)]).toEqual(['icns', b.length])
  const sizes: Record<string, number> = {}
  for (let at = 8; at < b.length; at += b.readUInt32BE(at + 4)) {
    expect(b.toString('latin1', at + 9, at + 12)).toBe('PNG')
    sizes[b.toString('latin1', at, at + 4)] = b.readUInt32BE(at + 8 + 16)
  }
  expect(sizes).toEqual({ icp4: 16, icp5: 32, ic07: 128, ic08: 256, ic09: 512, ic10: 1024, ic11: 32, ic12: 64, ic13: 256, ic14: 512 })
})
