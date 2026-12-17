// Per-frame values of a resolved layer (keys, colour and presets), and the key frame a layer carries.
import { describe, expect, it } from 'vitest'
import { createProject, DEFAULT_TRANSFORM } from '../src/index.js'
import { itemKeyFrame, itemTimelineFrame, resolveTimeline, speedKeyFrame, speedTimelineFrame } from '../src/resolve.js'
import type { Layer } from '../src/resolve.js'
import { clipValuesAt, layerValuesAt, NEUTRAL } from '../src/values.js'

const FX = (over: Record<string, unknown>) => ({ id: 'e1', effect: 'shake', on: true, settings: { at: 0, length: 10, strength: 1 }, channels: {}, ...over })

function setup(item: Record<string, unknown>, extra: { assets?: boolean } = {}) {
  const { project, sequence } = createProject('t')
  project.assets.a1 = { id: 'a1', path: 'media/a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: false, vfr: false, proxy: null, meta: {} } as never
  void extra
  sequence.tracks[0]!.items.push({ id: 'c1', type: 'clip', asset: 'a1', start: 100, in: 30, out: 90, version: 1, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM }, ...item } as never)
  return { project, sequences: new Map([[sequence.id, sequence]]), seq: sequence.id }
}
const layer = (s: ReturnType<typeof setup>, range = { start: 0, end: 1000 }): Layer => resolveTimeline(s.project, s.sequences, s.seq, range)[0]!
const X10 = { transform: { ...DEFAULT_TRANSFORM, x: { keys: [{ f: 30, v: 0 }, { f: 40, v: 10 }, { f: 50, v: 10 }] } } }

describe('layerValuesAt', () => {
  it('a plain layer gives its numbers and neutral colour', () => {
    const l = layer(setup({ transform: { ...DEFAULT_TRANSFORM, x: 12, opacity: 0.5 }, volumeDb: -6 }))
    expect(l.keyFrom).toBeUndefined()
    expect(layerValuesAt(l, 100)).toEqual({ ...NEUTRAL, x: 12, opacity: 0.5, volumeDb: -6 })
    expect(NEUTRAL).toMatchObject({ scale: 1, scaleX: 1, scaleY: 1, opacity: 1, exposure: 0, anchorX: 0, cropLeft: 0, washes: [] })
  })

  it('a keyed clip reads keys in source frames', () => {
    const l = layer(setup(X10))
    expect(l.keyFrom).toBe(30)
    expect(layerValuesAt(l, 100).x).toBe(0)
    expect(layerValuesAt(l, 110).x).toBe(10)
    expect(layerValuesAt(l, 105).x).toBe(5)
  })

  it('keyFrom after a start trim', () => {
    const l = layer(setup({ ...X10, start: 105, in: 35 }))
    expect(l.keyFrom).toBe(35)
    expect(layerValuesAt(l, 110).x).toBe(10)
  })

  it('keyFrom follows a range cut', () => {
    const l = layer(setup(X10), { start: 120, end: 130 })
    expect(l.start).toBe(120)
    expect(l.keyFrom).toBe(50)
  })

  it('a nested sequence item reads its own source frames', () => {
    const { project, sequence } = createProject('t')
    project.assets.a1 = { id: 'a1', path: 'media/a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: false, vfr: false, proxy: null, meta: {} } as never
    const child = { id: 'child', name: 'c', tracks: [{ id: 'ct', kind: 'video', name: 'c', muted: false, items: [{ id: 'c1', type: 'clip', asset: 'a1', start: 10, in: 30, out: 90, version: 1, volumeDb: 0, ...X10 }] }] }
    sequence.tracks[0]!.items.push({ id: 'n', type: 'sequence', start: 100, in: 0, out: 100, sequence: 'child', version: 1 } as never)
    const l = resolveTimeline(project, new Map([[sequence.id, sequence], ['child', child as never]]), sequence.id, { start: 0, end: 1000 })[0]!
    expect([l.start, l.keyFrom]).toEqual([110, 30])
    expect(layerValuesAt(l, 120).x).toBe(10)
  })

  it('a keyed scene counts in scene frames', () => {
    const { project, sequence } = createProject('t')
    sequence.tracks[0]!.items.push({ id: 's1', type: 'scene', src: 'scenes/a.html', start: 30, in: 20, duration: 60, props: {}, version: 1, transform: { ...DEFAULT_TRANSFORM, opacity: { keys: [{ f: 20, v: 0 }, { f: 40, v: 1 }] } } } as never)
    const l = resolveTimeline(project, new Map([[sequence.id, sequence]]), sequence.id, { start: 0, end: 1000 })[0]!
    expect(l.keyFrom).toBe(20)
    expect(layerValuesAt(l, 40).opacity).toBe(0.5)
  })

  it('presets add, multiply and wash', () => {
    const effects = [
      FX({ id: 'e1', channels: { x: [{ f: 30, v: 5 }], scale: [{ f: 30, v: 1.2 }] } }),
      FX({ id: 'e2', effect: 'flash', settings: { at: 0, length: 5, strength: 1, color: '#ff0000' }, channels: { wash: [{ f: 30, v: 0.5 }] } }),
    ]
    const l = layer(setup({ transform: { ...DEFAULT_TRANSFORM, x: 10, scale: 2 }, effects }))
    expect(layerValuesAt(l, 100)).toEqual({ ...NEUTRAL, x: 15, scale: 2.4, washes: [{ color: '#ff0000', amount: 0.5 }] })
  })

  it('a flash without a colour is white, without a wash channel adds nothing', () => {
    const l = layer(setup({ effects: [FX({ effect: 'flash', channels: { wash: [{ f: 30, v: 1 }] } }), FX({ id: 'e2', effect: 'flash' })] }))
    expect(layerValuesAt(l, 100).washes).toEqual([{ color: '#ffffff', amount: 1 }])
  })

  it('an effect switched off is not on the layer', () => {
    const l = layer(setup({ effects: [FX({ on: false, channels: { x: [{ f: 30, v: 5 }] } })] }))
    expect(l.effects).toBeUndefined()
    expect(l.keyFrom).toBeUndefined()
    expect(layerValuesAt(l, 100).x).toBe(0)
  })

  it('colour reads keys; volume reads fractional frames', () => {
    const l = layer(setup({ color: { exposure: { keys: [{ f: 30, v: 0 }, { f: 40, v: 1 }] }, saturation: -0.5 }, volumeDb: { keys: [{ f: 30, v: 0 }, { f: 40, v: -10 }] } }))
    const v = layerValuesAt(l, 102.5)
    expect([v.exposure, v.saturation, v.contrast, v.volumeDb]).toEqual([0.25, -0.5, 0, -2.5])
  })

  it('itemKeyFrame is the one mapping', () => {
    expect(itemKeyFrame({ type: 'clip', in: 30 } as never, 7)).toBe(37)
    expect(itemKeyFrame({ type: 'scene' } as never, 7)).toBe(7)
    expect(itemKeyFrame({ type: 'scene', in: 4 } as never, 7)).toBe(11)
  })

  it('itemTimelineFrame is its inverse: where a key time of the item falls on its timeline', () => {
    expect(itemTimelineFrame({ type: 'clip', start: 100, in: 30 } as never, 37)).toBe(107)
    expect(itemTimelineFrame({ type: 'scene', start: 50 } as never, 7)).toBe(57)
    expect(itemTimelineFrame({ type: 'scene', start: 50, in: 4 } as never, 11)).toBe(57)
    const clip = { type: 'clip', start: 100, in: 30 } as never
    expect(itemTimelineFrame(clip, itemKeyFrame(clip, 12))).toBe(112)
  })
})

describe('clipValuesAt', () => {
  it('reads a clip at its own key time with the effects that are on (as the Rust clip_values_at)', () => {
    // At timeline 10 from source frame 20, keyed x, shaken (on) and pushed in (off).
    const clip = {
      id: 'c', type: 'clip', start: 10, version: 1, asset: 'a', in: 20, out: 80, volumeDb: 0,
      transform: { x: { keys: [{ f: 20, v: 0 }, { f: 40, v: 100 }] }, y: 0, scale: 2, rotation: 0, opacity: 1, scaleX: 1.5 },
      effects: [
        FX({ channels: { x: [{ f: 20, v: 4 }, { f: 30, v: -4 }], y: [{ f: 20, v: -2 }, { f: 30, v: 2 }] } }),
        FX({ id: 'e2', effect: 'pushIn', on: false, channels: { scale: [{ f: 20, v: 1 }, { f: 30, v: 3 }] } }),
      ],
    } as never
    const v = clipValuesAt(clip, 20)
    expect([v.x, v.y, v.scale, v.scaleX]).toEqual([46, 2, 2, 1.5])
    const w = clipValuesAt(clip, 10)
    expect([w.x, w.y]).toEqual([4, -2])
  })
})

// Clip speed (stage 2): keys stay in source time and are read through the clip's time map. Plan: Open-VFX-Studio-dev
// plans/2026-12-17-clip-speed, Task 6.
describe('keys on a clip with speed', () => {
  const OP = { transform: { ...DEFAULT_TRANSFORM, opacity: { keys: [{ f: 10, v: 0 }, { f: 12, v: 1 }] } } }
  // 0.5x from source frame 10, 20 timeline frames.
  const HALF = { start: 0, in: 10, out: 20, speed: 0.5, speedFrom: 10, duration: 20, ...OP }
  // Reversed: source 19 down to 10 over 10 frames.
  const REV = { start: 100, in: 10, out: 20, speed: -1, speedFrom: 20, duration: 10, transform: { ...DEFAULT_TRANSFORM, opacity: { keys: [{ f: 10, v: 0 }, { f: 19, v: 1 }] } } }

  it('a 0.5x clip reads its keys at the key time of the timeline frame', () => {
    const l = layer(setup(HALF))
    expect(l.keyFrom).toBeUndefined()
    expect(layerValuesAt(l, 0).opacity).toBe(0)
    expect(layerValuesAt(l, 2).opacity).toBe(0.5) // key time 11
    expect(layerValuesAt(l, 3).opacity).toBe(0.75) // key time 11.5
    expect(layerValuesAt(l, 4).opacity).toBe(1)
  })

  it('a window cut reads the same values', () => {
    const l = layer(setup(HALF), { start: 1, end: 1000 })
    expect(l.speed?.cut).toBe(1)
    expect(layerValuesAt(l, 2).opacity).toBe(0.5)
  })

  it('a reversed clip reads its keys backwards', () => {
    const l = layer(setup(REV))
    expect(layerValuesAt(l, 100).opacity).toBe(1) // key time 19
    expect(layerValuesAt(l, 109).opacity).toBe(0) // key time 10
    expect(layerValuesAt(l, 104.5).opacity).toBe(0.5) // key time 14.5
  })

  it('clipValuesAt reads through the map', () => {
    expect(clipValuesAt({ type: 'clip', id: 'c', asset: 'a1', version: 1, volumeDb: 0, ...HALF } as never, 2).opacity).toBe(0.5)
    expect(clipValuesAt({ type: 'clip', id: 'c', asset: 'a1', version: 1, volumeDb: 0, ...REV } as never, 109).opacity).toBe(0)
  })

  it('itemKeyFrame rounds the key time; itemTimelineFrame is the first frame reaching a key, null outside', () => {
    const clip = { type: 'clip', ...HALF } as never
    expect([0, 1, 2, 3].map((t) => itemKeyFrame(clip, t))).toEqual([10, 11, 11, 12]) // 10, 10.5, 11, 11.5
    expect(itemTimelineFrame(clip, 11)).toBe(1)
    expect(itemTimelineFrame(clip, 19)).toBe(17)
    expect(itemTimelineFrame(clip, 9)).toBeNull()
    expect(itemTimelineFrame(clip, 21)).toBeNull()
    const rev = { type: 'clip', ...REV } as never
    expect(itemKeyFrame(rev, 0)).toBe(19)
    expect(itemTimelineFrame(rev, 19)).toBe(100)
    expect(itemTimelineFrame(rev, 10)).toBe(109)
    expect(itemTimelineFrame(rev, 20)).toBeNull()
  })

  it('speed keys are in speed frames: speedKeyFrame and speedTimelineFrame', () => {
    const clip = { type: 'clip', ...HALF, start: 50, speedCut: 6 } as never
    expect(speedKeyFrame(clip, 4)).toBe(10)
    expect(speedTimelineFrame(clip, 10)).toBe(54)
    const plain = { type: 'clip', ...HALF, start: 50 } as never
    expect(speedKeyFrame(plain, 4)).toBe(4)
    expect(speedTimelineFrame(plain, 4)).toBe(54)
  })
})
