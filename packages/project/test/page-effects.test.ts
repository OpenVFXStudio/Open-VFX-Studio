// Page effects (stage 3): an HTML effect page on a clip, in the schema, the resolved layers and per-frame props.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 2).
import { describe, expect, it } from 'vitest'
import { ClipItemSchema, createProject, DEFAULT_TRANSFORM, isEffectPath, isPageEffect, schemaVersion, type PageEffect } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'
import { withSpeed } from '../src/timemap.js'
import { layerPagePropsAt, layerValuesAt, pagePropsAt } from '../src/values.js'

const GLOW: PageEffect = {
  id: 'e1',
  effect: 'effects/glow.html',
  on: true,
  settings: { strength: { keys: [{ f: 0, v: 0 }, { f: 10, v: 1 }] }, tint: '#ff0000', soft: true },
}
const SHAKE = { id: 'e2', effect: 'shake', on: true, settings: { at: 0, length: 10, strength: 1 }, channels: { x: [{ f: 0, v: 4 }] } }

const clip = (over: Record<string, unknown> = {}) => ({ id: 'c1', type: 'clip', asset: 'a1', start: 100, in: 0, out: 60, version: 1, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM }, ...over })

function setup(item: Record<string, unknown>, kind: 'video' | 'image' | 'audio' = 'video') {
  const { project, sequence } = createProject('t')
  project.assets.a1 = { id: 'a1', path: 'media/a.mp4', kind, durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: false, vfr: false, proxy: null, meta: {} }
  sequence.tracks[0]!.items.push(item as never)
  return { project, sequences: new Map([[sequence.id, sequence]]), seq: sequence.id }
}
const layers = (s: ReturnType<typeof setup>) => resolveTimeline(s.project, s.sequences, s.seq, { start: 0, end: 1000 })

describe('page effects in the schema', () => {
  it('a clip with a page effect parses, and the effect is a page', () => {
    const c = ClipItemSchema.parse(clip({ effects: [GLOW] }))
    expect(c.effects).toEqual([GLOW])
    expect(isPageEffect(c.effects![0]!)).toBe(true)
  })

  it('a preset entry still parses and is no page', () => {
    const c = ClipItemSchema.parse(clip({ effects: [SHAKE, GLOW] }))
    expect(c.effects![0]).toEqual(SHAKE)
    expect(isPageEffect(c.effects![0]!)).toBe(false)
  })

  it.each([
    'glow',
    'effects/../x.html',
    'effects/a..b.html',
    'effects\\glow.html',
    'effects/glow/',
    'media/glow.html',
    'effects/',
    'effects//glow.html',
    'effects/./glow.html',
    'effects/.',
    'effects/c:glow.html',
    'effects/gl\u0001ow.html',
    'effects/gl\u007fow.html',
    'effects/glow.',
    'effects/glow ',
    'effects/dir./glow.html',
    'effects/dir /glow.html',
    'effects/nul.html',
    'effects/CON',
    'effects/aux/index.html',
    'effects/com1.html',
    'effects/Lpt9.x.html',
    'effects/prn',
  ])('refuses the effect path %j', (effect) => {
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, effect }] })).success).toBe(false)
  })

  it.each(['effects/glitch/index.html', 'effects/a/b.html', 'effects/a/b', 'effects/a/b/index.html'])('refuses %j: an effect page is one level under effects/', (effect) => {
    const r = ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, effect }] }))
    expect(r.success).toBe(false)
    expect(JSON.stringify(r.error?.issues)).toContain('one level under effects/')
    expect(isEffectPath(effect)).toBe(false)
  })

  it.each(['effects/glow', 'effects/글리치 효과.html', 'effects/.glow.html', 'effects/console.html', 'effects/com10.html', 'effects/nullify'])('takes the effect path %j', (effect) => {
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, effect }] })).success).toBe(true)
  })

  it.each(['ovs_x', '2x', 'a-b', '', 'x'.repeat(41), '__proto__', 'constructor', 'prototype'])('refuses the setting name %j', (name) => {
    // As JSON.parse gives it: an own property, even for __proto__.
    const settings = JSON.parse(JSON.stringify({ a: 1 }).replace('"a"', JSON.stringify(name))) as Record<string, number>
    expect(Object.keys(settings)).toEqual([name])
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, settings }] })).success).toBe(false)
  })

  it('refuses a setting value that is not a number, keys, text or a flag', () => {
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, settings: { a: null } }] })).success).toBe(false)
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, settings: { a: { keys: [] } } }] })).success).toBe(false)
    expect(ClipItemSchema.safeParse(clip({ effects: [{ ...GLOW, settings: { a: [1] } }] })).success).toBe(false)
  })

  it('a project with a page effect is schema 2', () => {
    const s = setup(clip({ effects: [GLOW] }))
    expect(schemaVersion(s.sequences.values())).toBe(2)
  })
})

describe('page effects in the layers', () => {
  it('a page effect that is on goes in pages, not effects, and the layer has keyFrom', () => {
    const [l] = layers(setup(clip({ in: 20, out: 80, effects: [SHAKE, GLOW, { ...GLOW, id: 'e3', on: false }] })))
    expect(l!.pages).toEqual([GLOW])
    expect(l!.effects).toEqual([SHAKE])
    expect(l!.keyFrom).toBe(20)
  })

  it('a page effect that is off gives no pages', () => {
    const [l] = layers(setup(clip({ effects: [{ ...GLOW, on: false }] })))
    expect(l!.pages).toBeUndefined()
    expect(l!.effects).toBeUndefined()
    expect('pages' in l!).toBe(false)
  })

  it('an image layer carries its pages', () => {
    const [l] = layers(setup(clip({ effects: [GLOW] }), 'image'))
    expect(l!.pages).toEqual([GLOW])
  })

  it('an audio layer carries none', () => {
    const ls = layers(setup(clip({ effects: [GLOW] }), 'audio'))
    expect(ls.map((l) => l.kind)).toEqual(['audio'])
    expect(ls[0]!.pages).toBeUndefined()
  })

  it('page effects add nothing to the layer values', () => {
    const [l] = layers(setup(clip({ effects: [GLOW] })))
    const [plain] = layers(setup(clip()))
    expect(layerValuesAt(l!, 105)).toEqual(layerValuesAt(plain!, 105))
  })
})

describe('page props', () => {
  it('numbers through their keys, text and flags as they are', () => {
    expect(pagePropsAt(GLOW, 5)).toEqual({ strength: 0.5, tint: '#ff0000', soft: true })
  })

  it('a plain number stays; a setting absent from the clip is absent', () => {
    expect(pagePropsAt({ ...GLOW, settings: { amount: 3 } }, 5)).toEqual({ amount: 3 })
  })

  it('a layer reads its pages at its key time', () => {
    const [l] = layers(setup(clip({ in: 0, out: 60, effects: [GLOW, { ...GLOW, id: 'e4', effect: 'effects/grain', settings: { size: 2 } }] })))
    expect(layerPagePropsAt(l!, 105)).toEqual([{ strength: 0.5, tint: '#ff0000', soft: true }, { size: 2 }])
    expect(layerPagePropsAt(l!, 100)[0]!.strength).toBe(0)
  })

  it('a layer without pages has no props', () => {
    const [l] = layers(setup(clip()))
    expect(layerPagePropsAt(l!, 105)).toEqual([])
  })

  it('on a 0.5x clip it reads at the map key time', () => {
    const slowed = withSpeed(clip({ effects: [GLOW] }) as never, 0.5, null)
    const [l] = layers(setup(slowed as never))
    expect(l!.speed).toBeDefined()
    // 10 timeline frames in at half speed is key time 5: strength 0.5.
    expect(layerPagePropsAt(l!, 110)[0]!.strength).toBe(0.5)
    expect(layerPagePropsAt(l!, 105)[0]!.strength).toBe(0.25)
  })
})
