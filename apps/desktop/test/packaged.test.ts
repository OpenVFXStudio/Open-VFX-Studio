// Whether this is a packaged app (packaged.ts). Electron says yes to any exe not called electron.exe, so also to a run
// from the source with our dev exe, which would then use the installed app's settings and its single-instance lock.
import { readdirSync, readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import { packagedApp } from '../src/identity.js'

const src = new URL('../src/', import.meta.url)
/** Every source file, those in folders too. */
const files = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.ts')).map((f) => f.replaceAll('\\', '/'))

it('an app folder given to Electron is a run from the source, whatever the exe is called', () => {
  expect(packagedApp(true, true)).toBe(false)
  expect(packagedApp(false, true)).toBe(false)
  expect(packagedApp(true, undefined)).toBe(true)
})

it('nothing else asks Electron itself', () => {
  const asks = files.filter((f) => f !== 'packaged.ts' && /\bapp\.isPackaged\b(?!\s*\*\/)/.test(readFileSync(new URL(f, src), 'utf8')))
  expect(asks).toEqual([])
})

it('every message box says whose it is: without a title Windows shows the package name, "desktop"', () => {
  const boxes = files.flatMap((f) => [...readFileSync(new URL(f, src), 'utf8').matchAll(/type: '(?:question|error|warning|info)'[\s\S]{0,400}?buttons:/g)].map((m) => ({ f, box: m[0] })))
  expect(boxes.length).toBeGreaterThanOrEqual(4)
  expect(boxes.filter((b) => !b.box.includes("title: 'Open VFX Studio'"))).toEqual([])
})
