import { describe, it, expect, beforeAll } from 'vitest'
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const out = path.join(root, 'dist', 'scene-runtime.js')

type Mods = Record<string, any>
const g = globalThis as unknown as { __ovs_modules?: Mods }

describe('scene runtime bundle', () => {
  beforeAll(() => {
    execFileSync(process.execPath, [path.join(root, 'build-runtime.mjs')], { cwd: root, stdio: 'pipe' })
    // Evaluate the IIFE in this jsdom realm, as the page would.
    ;(0, eval)(readFileSync(out, 'utf8'))
  }, 60000)

  it('defines the five modules on globalThis.__ovs_modules', () => {
    const m = g.__ovs_modules!
    expect(Object.keys(m).sort()).toEqual(['@ovs/scene', 'react', 'react-dom', 'react-dom/client', 'react/jsx-runtime'])
    expect(typeof m.react.createElement).toBe('function')
    expect(typeof m['react/jsx-runtime'].jsx).toBe('function')
    expect(typeof m['react-dom'].flushSync).toBe('function')
    expect(typeof m['react-dom/client'].createRoot).toBe('function')
    expect(typeof m['@ovs/scene'].mountScene).toBe('function')
    expect(typeof m['@ovs/scene'].interpolate).toBe('function')
  })

  it('mountScene sets window.__ovs and seek re-renders with the new frame', async () => {
    const { mountScene, useFrame } = g.__ovs_modules!['@ovs/scene']
    const { createElement: h } = g.__ovs_modules!.react
    const Tiny = () => h('div', { id: 'f' }, String(useFrame()))
    mountScene(Tiny, { durationInFrames: 12 }, { fps: 30, width: 64, height: 48, holdTimeoutMs: 1000 })
    const ovs = window.__ovs!
    expect(ovs.durationInFrames).toBe(12)
    await ovs.ready
    expect(document.getElementById('f')!.textContent).toBe('0')
    await ovs.seek(7)
    expect(document.getElementById('f')!.textContent).toBe('7')
  })

  it('ships MIT notices and no GPL text', () => {
    expect(existsSync(path.join(root, "dist", ".LICENSES.txt"))).toBe(true)
    const lic = readFileSync(path.join(root, 'dist', '.LICENSES.txt'), 'utf8')
    expect(lic).toMatch(/react-dom/)
    expect(lic).toMatch(/MIT License/)
    expect(readFileSync(out, 'utf8')).not.toMatch(/GNU General Public License/i)
  })
})

describe('the HTML scene runtime bundle', () => {
  it('is built next to the React runtime, installs window.ovs and carries no React', async () => {
    execFileSync(process.execPath, [path.join(root, 'build-runtime.mjs')], { cwd: root, stdio: 'pipe' })
    const file = path.join(root, 'dist', 'scene-html-runtime.js')
    const js = readFileSync(file, 'utf8')
    expect(js).not.toMatch(/react.production|__SECRET_INTERNALS/)
    const { JSDOM } = await import('jsdom')
    const dom = new JSDOM('<!doctype html><body></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as any
    w.__OVS_CONFIG__ = { fps: 30, durationInFrames: 9 }
    w.eval(js)
    expect(typeof w.ovs.transition).toBe('function')
    expect(w.__ovs.durationInFrames).toBe(9)
    expect(w.__ovs.forwardOnly).toBe(true)
  }, 60000)
})

describe('the effect page runtime bundle', () => {
  it('is built next to the scene runtimes, installs ovs.shader on the jump clock and carries no React', async () => {
    execFileSync(process.execPath, [path.join(root, 'build-runtime.mjs')], { cwd: root, stdio: 'pipe' })
    const js = readFileSync(path.join(root, 'dist', 'effect-runtime.js'), 'utf8')
    expect(js).not.toMatch(/react.production|__SECRET_INTERNALS/)
    const { JSDOM } = await import('jsdom')
    const dom = new JSDOM('<!doctype html><body></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as any
    w.eval(js)
    expect(typeof w.ovs.shader).toBe('function')
    expect(typeof w.ovs.transition).toBe('function')
    expect(w.ovs.output.tagName).toBe('CANVAS')
    expect(w.__ovs.forwardOnly).toBe(false)
  }, 60000)
})

describe('the checked scene libraries', () => {
  it('ship as one ES module each, with their licence notices and no GPL', () => {
    execFileSync(process.execPath, [path.join(root, 'build-runtime.mjs')], { cwd: root, stdio: 'pipe' })
    const dir = path.join(root, 'dist', 'scene-libs')
    for (const name of ['three', 'lottie-web', 'd3', 'animejs', 'motion']) {
      const js = readFileSync(path.join(dir, name + '.js'), 'utf8')
      expect(js, name).toMatch(/\bexport\s*\{/)
      expect(js, name).not.toMatch(/GNU General Public License/i)
    }
    const lic = readFileSync(path.join(dir, '.LICENSES.txt'), 'utf8')
    for (const pkg of ['three@', 'lottie-web@', 'd3-selection@', 'animejs@', 'motion@']) expect(lic).toContain(pkg)
  }, 60000)
})

describe('the caption page bundle', () => {
  it('is built next to the scene runtimes and draws one caption after another into the page', async () => {
    execFileSync(process.execPath, [path.join(root, 'build-runtime.mjs')], { cwd: root, stdio: 'pipe' })
    const { JSDOM } = await import('jsdom')
    const dom = new JSDOM('<!doctype html><body></body>', { runScripts: 'outside-only' })
    const w = dom.window as any
    w.eval(readFileSync(path.join(root, 'dist', 'caption-runtime.js'), 'utf8'))
    w.__ovsCaption('하나', {}, 1920, 1080, 1)
    w.__ovsCaption('둘', {}, 1920, 1080, 1)
    expect(w.document.body.textContent).toBe('둘')
    expect(w.__ovsCaption('  ', {}, 1920, 1080, 1)).toBeNull()
  }, 60000)
})
