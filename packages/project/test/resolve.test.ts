// Clip speed (stage 2): a clip with speed resolves to layers that carry its time map; their source starts at the frame
// the map shows at the layer's first frame. Plan: Open-VFX-Studio-dev plans/2026-12-17-clip-speed, Task 6.
import { describe, expect, it } from 'vitest'
import { createProject, DEFAULT_TRANSFORM } from '../src/index.js'
import { resolveTimeline, type Layer } from '../src/resolve.js'

const FPS = 30

function setup(item: Record<string, unknown>, hasAudio = false) {
  const { project, sequence } = createProject('t')
  project.assets.a1 = { id: 'a1', path: 'media/a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio, vfr: false, proxy: null, meta: {} } as never
  sequence.tracks[0]!.items.push({ id: 'c1', type: 'clip', asset: 'a1', start: 0, version: 1, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM }, ...item } as never)
  return { project, sequences: new Map([[sequence.id, sequence]]), seq: sequence.id }
}
const layers = (s: ReturnType<typeof setup>, range = { start: 0, end: 1000 }): Layer[] => resolveTimeline(s.project, s.sequences, s.seq, range)
const inSec = (l: Layer) => (l.source as { inSec: number }).inSec

// 0.5x from source frame 10: 20 timeline frames show source 10..19.
const HALF = { in: 10, out: 20, speed: 0.5, speedFrom: 10, duration: 20 }

describe('resolve: clip speed', () => {
  it('a 0.5x clip resolves from its in point over its duration, with its map', () => {
    const [l] = layers(setup(HALF))
    expect([l!.start, l!.end]).toEqual([0, 20])
    expect(inSec(l!)).toBe(10 / FPS)
    expect(l!.speed).toEqual({ speed: 0.5, from: 10, cut: 0 })
  })

  it('a window starting 3 frames in adds 3 to the cut and starts at the frame shown there', () => {
    const [l] = layers(setup(HALF), { start: 3, end: 1000 })
    expect(l!.start).toBe(3)
    expect(l!.speed).toEqual({ speed: 0.5, from: 10, cut: 3 })
    expect(inSec(l!)).toBe(11 / FPS)
  })

  it('the cut is the clip speedCut plus the window cut', () => {
    const [l] = layers(setup({ ...HALF, speedCut: 4, in: 12, out: 20, duration: 16 }), { start: 3, end: 1000 })
    expect(l!.speed).toEqual({ speed: 0.5, from: 10, cut: 7 })
    expect(inSec(l!)).toBe(13 / FPS)
  })

  it('a 2x clip skips frames', () => {
    const [l] = layers(setup({ in: 0, out: 11, speed: 2, speedFrom: 0, duration: 6 }), { start: 1, end: 1000 })
    expect([l!.start, l!.end]).toEqual([1, 6])
    expect(inSec(l!)).toBe(2 / FPS)
  })

  it('a reversed clip starts at the end of its range', () => {
    const rev = { in: 10, out: 20, speed: -1, speedFrom: 20, duration: 10 }
    const [l] = layers(setup(rev))
    expect(inSec(l!)).toBe(19 / FPS)
    expect(l!.speed).toEqual({ speed: -1, from: 20, cut: 0 })
    const [w] = layers(setup(rev), { start: 3, end: 1000 })
    expect(inSec(w!)).toBe(16 / FPS)
  })

  it('a keyed clip with speed carries its map, not keyFrom; its audio layer carries it too', () => {
    const keyed = { ...HALF, transform: { ...DEFAULT_TRANSFORM, opacity: { keys: [{ f: 10, v: 0 }, { f: 12, v: 1 }] } } }
    const ls = layers(setup(keyed, true))
    expect(ls.map((l) => l.kind)).toEqual(['video', 'audio'])
    for (const l of ls) {
      expect(l.keyFrom).toBeUndefined()
      expect(l.speed).toEqual({ speed: 0.5, from: 10, cut: 0 })
    }
  })

  it('a clip without speed has no map', () => {
    const [l] = layers(setup({ in: 10, out: 20 }))
    expect(l!.speed).toBeUndefined()
    expect('speed' in l!).toBe(false)
  })
})
